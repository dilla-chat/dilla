//! The thread pane (ThreadView.tsx, ThreadPane.css): the root, a rule with the reply count, the replies and the thread's own
//! composer. It reads the client's `AppState::threads` through the [`SlotCx`] its own window's shell last drew (see the
//! module docs), and
//! sends through [`dilla_client::features::threads::Threads`]. Opening it leaves the composer unfocused (wave B parity round 2).

use std::rc::Rc;

use dilla_client::state::bot::Conversation;
use dilla_client::state::threads::{OpenThread, ThreadData};
use dilla_client::state::{
    AppState, DividerKey, MessageId, TimelineItem, TimelineItemState, UserId,
};
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::button::{Button, ButtonVariant};
use dilla_desktop_ui::components::empty_state::EmptyState;
use dilla_desktop_ui::components::icon_button::{IconButton, IconButtonSize};
use dilla_desktop_ui::components::threads::{
    ListParts, PaneParts, ThreadRow, ThreadRowKind, composer_box, list_pane, pane, thread_row,
};
use dilla_desktop_ui::text::{line, line_height};
use dilla_desktop_ui::tokens::{color, font, text};
use gpui::StatefulInteractiveElement as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render, ScrollHandle,
    SharedString, Styled, Subscription, Window, div, px,
};
use gpui_component::input::{Enter, InputEvent, MoveDown, MoveUp, TextareaState};

use super::{close_thread, current, open_of, time_of};
use crate::screens::FocusNext;
use crate::screens::composer::{MentionPicker, mention_list};
use crate::screens::messages::composing::{self, Blocked};
use crate::screens::messages::mentions::{ChannelLink, MentionOption, SpoilerMode, SpoilerPill};
use crate::screens::messages::row_menu;
use crate::screens::messages::selection::{self, LogSelection, Pane, TextMap};
use crate::screens::restored;
use crate::screens::timeline::{UnreadAt, unread_among};
use crate::strings::{t, tf};
use crate::{tracked_box, tracked_focus};

/// Why the thread's reply composer cannot send (ThreadView `blocked`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ThreadBlock {
    /// The channel composer's reasons that hold here too: the viewer's own timeout, the trust gate.
    Composer(Blocked),
    /// The channel's bits deny sending: `chperm.cannotSend`.
    CannotSend,
}

/// Who wrote `item`, a thread's root or a reply.
fn author_of(ctx: &crate::slots::SlotCx, item: &TimelineItem) -> String {
    let name = |user| crate::screens::dms::names::name_in(&ctx.state, ctx.channel, user);
    item.sender_user.map_or_else(String::new, name)
}

/// ThreadView `blocked` at `now_s`: the viewer's own timeout in the community first, then the channel's bits, then the
/// trust gate the channel's composer pauses on ([`composing::trust_block`]: the core refuses a reply on the same gate).
pub(super) fn thread_block(
    state: &dilla_client::state::AppState,
    channel: dilla_client::state::ChannelId,
    now_s: u64,
) -> Option<ThreadBlock> {
    if let Some(expires) = state
        .channel(channel)
        .and_then(|c| composing::timed_out(state, c, now_s))
    {
        return Some(ThreadBlock::Composer(Blocked::TimedOut(expires)));
    }
    if !state.threads.can_send(channel) {
        return Some(ThreadBlock::CannotSend);
    }
    composing::trust_block(state, channel).map(ThreadBlock::Composer)
}

/// `.d-thread-pane__composer .d-composer` padding 8px 12px 12px.
const COMPOSER_TOP: f32 = 8.0;
const COMPOSER_BOTTOM: f32 = 12.0;
/// Extra space between the list and the composer's top edge. No CSS rule of the web gives it: ThreadPane.css:44 pads the
/// composer 8px and CommandPicker.css:71 lifts the list 6px (`bottom: calc(100% + 6px)`), which the list's own gap and the
/// padding above already draw; the web frame still has the list 4px higher (the reference of `threads/command-list`).
const POPUP_GAP: f32 = 4.0;
/// The "new messages" divider's padding and gap (the channel log's: 4px, 10px).
const NEW_PAD: f32 = 4.0;
const NEW_GAP: f32 = 10.0;
/// The "new messages" divider's rule (the channel log's: 1px of the accent).
const NEW_RULE: f32 = 1.0;
/// The hover toolbar's gap between its buttons (MessageRow.css `__toolbar` gap 2px).
const TOOL_GAP: f32 = 2.0;

/// What the pane does with its field once a send has answered.
#[derive(Debug, PartialEq, Eq)]
enum AfterSend {
    /// The reply went out: clear the stored draft.
    ClearDraft,
    /// The send failed and the field is still empty: put the typed text back.
    Restore,
    /// The send failed but something was typed since: leave the field alone.
    Keep,
}

/// The choice after a send: a sent reply clears the draft; a failed one restores the typed text only into an empty field.
fn after_send(sent: bool, field_now: &str) -> AfterSend {
    if sent {
        AfterSend::ClearDraft
    } else if field_now.is_empty() {
        AfterSend::Restore
    } else {
        AfterSend::Keep
    }
}

/// Whether the pane draws its "load earlier" button, and whether it can be pressed: `None` without one (no thread read, or
/// no older replies), `Some(enabled)` otherwise; it is disabled while an older page is being read.
pub fn earlier_shown(data: Option<&ThreadData>, loading: bool) -> Option<bool> {
    data.filter(|d| d.has_earlier).map(|_| !loading)
}

/// Task 28 item 12 (ThreadView.tsx's MessageItem rows): what a thread message offers: Edit and Delete for the message of
/// `viewer` (from any of their devices) once it is stored (an id and a seq, read as sent); and (review A M4) Remove for
/// everyone on another person's stored message, for a reader whose channel `bits` are known and hold manage_messages
/// (`may_remove_for_everyone`).
pub fn row_actions(
    item: &TimelineItem,
    viewer: Option<UserId>,
    bits: Option<u64>,
) -> Vec<&'static str> {
    let stored = item.state == TimelineItemState::Ok && item.msg_id.is_some() && item.seq.is_some();
    if !stored {
        return Vec::new();
    }
    let mut out = if item.mine(viewer) {
        vec!["edit", "delete"]
    } else if dilla_client::features::moderation::may_remove_for_everyone(false, true, bits) {
        vec![crate::screens::messages::actions::MODERATE_REMOVE]
    } else {
        Vec::new()
    };
    // Mark unread is on every stored message (the pane leaves it off the root, which is no reply of the thread).
    out.push(crate::screens::messages::actions::MARK_UNREAD);
    // React is on every stored message, the root's too (the log's own rule, `reactions::message_actions`).
    out.push(REACT);
    out
}

/// Where the first unread reply of the open thread `open` is, from the marker its pane opened with
/// ([`DividerKey`]): the divider sits above that reply.
pub fn unread_of(state: &AppState, open: OpenThread) -> UnreadAt {
    let key = DividerKey {
        channel: open.channel,
        thread: Some(open.root),
    };
    match (
        state.dividers.get(&key),
        state.threads.threads.get(&open.root),
    ) {
        (Some(marker), Some(d)) if d.channel == open.channel => {
            unread_among(&d.replies, state.account.user_id, d.has_earlier, *marker)
        }
        _ => UnreadAt::None,
    }
}

/// The pane's "new messages" divider over the reply it sits above (the channel log's, in the pane's width).
fn new_divider(reply: gpui::AnyElement) -> gpui::AnyElement {
    let size = text::MICRO;
    let rule = div()
        .flex()
        .items_center()
        .gap(px(NEW_GAP))
        .py(px(NEW_PAD))
        .child(
            line(
                t("messages.newDivider").to_uppercase(),
                size,
                dilla_desktop_ui::text::root_line_height(size),
                color::ACCENT,
            )
            .weight(font::WEIGHT_LABEL)
            .tracking(crate::screens::LABEL_TRACKING_WIDE),
        )
        .child(div().flex_1().h(px(NEW_RULE)).bg(color::ACCENT));
    div()
        .child(tracked_box("thread-new-divider", rule))
        .child(reply)
        .into_any_element()
}

/// One button of a row's hover toolbar, findable by `selector` (a test drives it as a person does: hover, then click).
fn tool(selector: String, button: IconButton) -> impl IntoElement {
    let id = SharedString::from(format!("{selector}-box"));
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .child(button)
}

/// The pane's React action (the toolbar's button and the menu's entry).
pub(super) const REACT: &str = "react";

/// The thread pane's React on `item`: the emoji grid of the pane's own target opens, and Escape returns the focus to what
/// asked.
pub fn react_row(
    ctx: &crate::slots::SlotCx,
    item: &TimelineItem,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if let Some(action) = crate::screens::reactions::thread_message_actions(item).first() {
        (action.run)(ctx, window, cx);
    }
}

/// The thread pane's Edit on `item`: the messages area's editor opens on it, in its place.
pub fn edit_row(
    ctx: &crate::slots::SlotCx,
    item: &TimelineItem,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if let Some(ui) = crate::screens::messages::ui::handle(window, cx) {
        ui.update(cx, |ui, cx| ui.begin_edit(ctx, item, window, cx));
    }
}

/// The thread pane's Delete on `item` of `channel`: the messages area's delete dialog asks first.
pub fn delete_row(
    channel: dilla_client::state::ChannelId,
    item: &TimelineItem,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let (Some(msg), Some(ui)) = (
        item.msg_id,
        crate::screens::messages::ui::handle(window, cx),
    ) else {
        return;
    };
    ui.update(cx, |ui, cx| ui.ask_delete(channel, msg, cx));
}

/// The conversation of `open`'s composer: its own command memory, private rows and message lookups (CommandHost.tsx:74).
fn conversation(open: OpenThread) -> Conversation {
    Conversation {
        channel: open.channel,
        thread: Some(open.root),
    }
}

/// Emitted when the thread composer sends: the thread's root and the text.
pub struct Sent(pub MessageId, pub String);

/// The thread pane's scope for what its rows remember of their entrances (`motion::scope`).
pub const THREAD_SCOPE: &str = "thread-log";

pub struct PaneView {
    /// The window this pane is drawn in: it reads and sends through that window's shell view only.
    window: gpui::WindowId,
    input: Entity<TextareaState>,
    close_focus: FocusHandle,
    /// A send is in flight: the field is empty but the draft is kept until the send succeeds.
    in_flight: bool,
    /// The root whose draft the field currently holds.
    shown: Option<MessageId>,
    /// The "load earlier" press is in flight (ThreadView's pages read apart from the open thread's own read).
    loading_earlier: bool,
    /// The replies' scroll, to bring the first unread reply into view and to know whether it is out of view.
    scroll: ScrollHandle,
    /// "Jump to first unread" was pressed: the next draw scrolls the divider's reply to the top.
    jump_unread: bool,
    /// The pane's log mount and the entrances of its rows (Task 36c), per thread.
    log: crate::screens::messages::ui::LogEntrances<MessageId>,
    /// The pane's message area (the root, the rule and the replies) as one focus container, for the keyboard-only ring's
    /// focus-in latch (Ruling R23); the composer is outside it.
    rows_focus: FocusHandle,
    /// Each readable row's focus handle, by the message's key (kept while the row is in the pane).
    row_focus: std::collections::HashMap<String, FocusHandle>,
    /// Each row's `#channel` pills' focus handles, one per link, by the message's key (kept while the row is in the pane).
    pill_focus: std::collections::HashMap<String, Vec<FocusHandle>>,
    /// Each row's hidden spoilers' focus handles, one per spoiler, by the message's key (kept while the row is in the pane).
    spoiler_focus: std::collections::HashMap<String, Vec<FocusHandle>>,
    /// The row that held the focus last (the roving stop while it is in the pane).
    active: Option<String>,
    /// The latch's focus-in subscription is made.
    latched: bool,
    /// The mention list's chosen line and closed `@`: the channel composer's own picker, over this thread's channel.
    mentions: MentionPicker,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Sent> for PaneView {}

impl Focusable for PaneView {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl PaneView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).submit_on_enter(true));
        let sub = cx.subscribe_in(&input, window, Self::on_input_event);
        Self {
            window: window.window_handle().window_id(),
            input,
            close_focus: cx.focus_handle().tab_stop(true),
            in_flight: false,
            shown: None,
            loading_earlier: false,
            scroll: ScrollHandle::new(),
            jump_unread: false,
            log: Default::default(),
            rows_focus: cx.focus_handle(),
            row_focus: Default::default(),
            pill_focus: Default::default(),
            spoiler_focus: Default::default(),
            active: None,
            latched: false,
            mentions: MentionPicker::default(),
            _subscriptions: vec![sub],
        }
    }

    /// Whether drawing the pane's log for thread `root` mounts it anew (tests).
    #[cfg(test)]
    pub(super) fn log_remounts(&self, root: MessageId) -> bool {
        self.log.remounts(root)
    }

    /// How long the log's row `key` has been entering at `now`, and its delay (tests).
    #[cfg(test)]
    pub(super) fn log_of(
        &self,
        key: &str,
        now: std::time::Instant,
    ) -> Option<(std::time::Duration, std::time::Duration)> {
        self.log.of(key, now)
    }

    /// The composer's field (tests drive it).
    #[cfg(test)]
    pub(super) fn input(&self) -> Entity<TextareaState> {
        self.input.clone()
    }

    fn on_input_event(
        &mut self,
        input: &Entity<TextareaState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ctx) = current(self.window, cx) else {
            return;
        };
        let Some(open) = open_of(&ctx, cx) else {
            return;
        };
        let wid = window.window_handle().window_id();
        match event {
            InputEvent::Change => {
                self.mentions.typed();
                let at = at_thread(&ctx, open);
                let field = input.read(cx).focus_handle(cx);
                let picked =
                    crate::screens::messages::shortcodes::take_picker_inserts(wid, &field, cx);
                self.mentions.after_change(input, &at, picked, window, cx);
                // A thread's draft is its own, apart from the channel's (`threads.draft.<root>`).
                if !self.in_flight
                    && let Some(client) = &ctx.client
                {
                    client
                        .threads()
                        .set_draft(open.root, &input.read(cx).value());
                }
                // The `/` list reads the draft this composer reports, as the channel's does (composer.rs). Only a draft
                // typed here counts: the field also changes as the pane loads another thread's draft.
                let focus = input.read(cx).focus_handle(cx);
                if focus.is_focused(window) {
                    crate::screens::commands::set_composer(wid, &focus, cx);
                    crate::screens::commands::draft_changed(wid, &input.read(cx).value(), cx);
                }
                cx.notify();
            }
            InputEvent::PressEnter { shift: false, .. } => {
                let composing = input
                    .update(cx, |s, cx| s.marked_text_range(window, cx))
                    .is_some();
                // A picked command's chips are what is sent (composer.rs `send`), while this composer's own are shown.
                let focus = input.read(cx).focus_handle(cx);
                // An open mention list takes Enter first: it inserts the chosen name (composer.rs).
                if !composing {
                    let lines = self.mention_lines(&ctx, open, window, cx);
                    if let Some(option) = self.mentions.chosen(&lines) {
                        self.mentions.insert(&option, input, window, cx);
                        return;
                    }
                }
                if crate::screens::commands::chips::hold_unnamed_member(&ctx, &focus, wid, cx) {
                    window.refresh();
                    return;
                }
                let draft = crate::screens::commands::chips::draft(&ctx, &focus, wid, cx)
                    .unwrap_or_else(|| input.read(cx).value().to_string());
                // A reader who cannot send has a disabled composer (ThreadView `blocked`), and so does a reply into a
                // conversation the trust gate holds: the Enter that reaches here sends nothing.
                if composing
                    || draft.trim().is_empty()
                    || thread_block(&ctx.state, open.channel, ctx.clock.now()).is_some()
                {
                    return;
                }
                // The Bot area decides first, as for the channel's composer: a literal text or `//x` is posted into the
                // thread, a built-in answers privately or runs in it, and a command still lacking arguments keeps its
                // draft. Names are encoded back to their tokens after, as the channel's composer does (`encode_for`).
                let at_thread = at_thread(&ctx, open);
                let draft = match crate::screens::commands::on_send_in(
                    &at_thread,
                    Some(open.root),
                    Some(&focus),
                    &draft,
                    &|t| crate::screens::composer::encode_for(&at_thread, t, &self.mentions.picks),
                    wid,
                    cx,
                ) {
                    crate::screens::commands::SendDecision::Post(text) => {
                        crate::screens::composer::encode_for(
                            &at_thread,
                            &text,
                            &self.mentions.picks,
                        )
                    }
                    crate::screens::commands::SendDecision::Handled => {
                        self.mentions.reset();
                        input.update(cx, |s, cx| s.set_value("", window, cx));
                        if let Some(client) = &ctx.client {
                            client.threads().set_draft(open.root, "");
                        }
                        cx.notify();
                        return;
                    }
                    crate::screens::commands::SendDecision::Keep => return,
                };
                self.in_flight = true;
                // A failed send puts back what was typed (`@name`), never the encoded tokens it was posted as.
                let typed = input.read(cx).value().to_string();
                self.mentions.reset();
                input.update(cx, |s, cx| s.set_value("", window, cx));
                if let Some(client) = ctx.client.clone() {
                    let done =
                        client
                            .threads()
                            .send_in_thread(open.channel, open.root, draft.clone());
                    let (root, text) = (open.root, typed);
                    // The draft is cleared when the send has succeeded; a failed send puts the text back (ThreadView `send`).
                    cx.spawn_in(window, async move |this, cx| {
                        let sent = matches!(done.await, Ok(Ok(_)));
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.in_flight = false;
                            match after_send(sent, this.input.read(cx).value().as_ref()) {
                                AfterSend::ClearDraft => client.threads().set_draft(root, ""),
                                AfterSend::Restore => {
                                    this.input.update(cx, |s, cx| s.set_value(text, window, cx));
                                }
                                AfterSend::Keep => {}
                            }
                        });
                    })
                    .detach();
                } else {
                    self.in_flight = false;
                }
                cx.emit(Sent(open.root, draft));
                cx.notify();
            }
            _ => {}
        }
    }

    /// The mention list's lines for the field now, over the thread's channel: empty while it is closed, while the composer is
    /// blocked, and while the `/` command list or a picked command's chips have the field (the two lists never show
    /// together).
    pub(super) fn mention_lines(
        &self,
        ctx: &crate::slots::SlotCx,
        open: OpenThread,
        window: &Window,
        cx: &mut gpui::App,
    ) -> Vec<MentionOption> {
        let at = at_thread(ctx, open);
        let draft = self.input.read(cx).value();
        let command = draft.starts_with('/') && !draft.starts_with("//");
        let focus = self.input.read(cx).focus_handle(cx);
        let wid = window.window_handle().window_id();
        if command
            || thread_block(&at.state, open.channel, at.clock.now()).is_some()
            || crate::screens::commands::chips::draft(&at, &focus, wid, cx).is_some()
        {
            return Vec::new();
        }
        self.mentions.options(&self.input, &at, cx)
    }

    /// One navigation key offered to the mention list first; true when it was used (the caller stops the key there).
    pub(super) fn mention_nav(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ctx) = current(self.window, cx) else {
            return false;
        };
        let Some(open) = open_of(&ctx, cx) else {
            return false;
        };
        let lines = self.mention_lines(&ctx, open, window, cx);
        if !self.mentions.nav(key, &lines, &self.input, window, cx) {
            return false;
        }
        cx.notify();
        true
    }

    /// The field holds the open thread's draft, not the previous thread's.
    ///
    /// Task 31 (Task 30's memory): the draft of an uncertain command of this thread comes back before the stored draft, as
    /// the channel composer's load prefers it (`loaded_draft`).
    fn settle_draft(&mut self, open: OpenThread, window: &mut Window, cx: &mut Context<Self>) {
        let (root, at) = (open.root, conversation(open));
        if self.shown == Some(root) {
            return;
        }
        self.shown = Some(root);
        self.mentions.reset();
        // Another thread starts with an empty picker, as the web's `key={rootMsgId}` remounts its composer.
        let focus = self.input.read(cx).focus_handle(cx);
        crate::screens::commands::reset_composer(self.window, &focus, cx);
        let draft = current(self.window, cx)
            .and_then(|c| {
                c.client.map(|client| {
                    crate::screens::commands::with_memory(&client, |m| m.take_reopen(at))
                        .unwrap_or_else(|| client.threads().draft(root))
                })
            })
            .unwrap_or_default();
        self.input
            .update(cx, |s, cx| s.set_value(draft, window, cx));
    }

    /// The composer's field and the root whose draft it holds (`None` while no thread is shown).
    pub(super) fn composer(&self, cx: &gpui::App) -> Option<(FocusHandle, MessageId)> {
        Some((self.input.read(cx).focus_handle(cx), self.shown?))
    }

    /// The pane was closed: its composer's picker starts empty when it opens again, and its draft is read afresh.
    pub(super) fn closed(&mut self, cx: &mut Context<Self>) {
        // The web unmounts the pane's log with it: it mounts anew (and enters again) when a thread opens.
        self.log.unmount();
        if self.shown.take().is_some() {
            let focus = self.input.read(cx).focus_handle(cx);
            crate::screens::commands::reset_composer(self.window, &focus, cx);
        }
    }

    /// Task 30 (CommandHost.tsx:293-296): a command run from this thread's composer whose answer was uncertain comes back
    /// into it, so the list opens on the same draft and a resend is the same request. The draft the window was handed
    /// (`commands::reopen`) is taken first, else the one the command memory keeps for this thread. Only for the composer
    /// of the thread it was typed in, and of the client that ran it.
    fn reopen(&mut self, open: OpenThread, window: &mut Window, cx: &mut Context<Self>) {
        let at = conversation(open);
        let wid = window.window_handle().window_id();
        let client = current(self.window, cx).and_then(|c| c.client);
        let serial = client.as_ref().map(|c| c.serial());
        let handed = crate::screens::commands::take_reopen(wid, serial, at, cx);
        let text = handed.or_else(|| {
            client
                .as_ref()
                .and_then(|c| crate::screens::commands::with_memory(c, |m| m.take_reopen(at)))
        });
        if let Some(text) = text {
            self.input
                .update(cx, |s, cx| s.set_value(text.clone(), window, cx));
            let focus = self.input.read(cx).focus_handle(cx);
            crate::screens::commands::set_composer(wid, &focus, cx);
            crate::screens::commands::draft_changed(wid, &text, cx);
        }
    }

    /// The pane's readable rows as one roving stop ([`PaneRows`]): their focus handles are made and kept while the row is in
    /// the pane, and the row that holds the focus becomes the active one.
    #[allow(clippy::too_many_arguments)]
    fn pane_rows(
        &mut self,
        data: Option<&ThreadData>,
        lead: usize,
        thread: MessageId,
        ctx: &crate::slots::SlotCx,
        ui: Option<&Entity<crate::screens::messages::ui::MessageUi>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PaneRows {
        // The root, then the replies; a blocked person's collapsed row keeps its own tab stop and is no part of the order.
        let keys: Vec<String> = data
            .map(|d| {
                d.root
                    .iter()
                    .chain(d.replies.iter())
                    .filter(|i| !hidden_as_blocked(ctx, i, ui, cx))
                    .map(|i| i.key.clone())
                    .collect()
            })
            .unwrap_or_default();
        self.row_focus.retain(|k, _| keys.contains(k));
        let mut order = Vec::with_capacity(keys.len());
        for key in &keys {
            let handle = self
                .row_focus
                .entry(key.clone())
                .or_insert_with(|| cx.focus_handle())
                .clone();
            if handle.contains_focused(window, cx) {
                self.active = Some(key.clone());
            }
            order.push((key.clone(), handle));
        }
        // The newest reply, else the root, until a row has held the focus.
        let stop = self
            .active
            .clone()
            .filter(|a| keys.contains(a))
            .or_else(|| keys.last().cloned());
        let at = data
            .map(|d| {
                d.replies
                    .iter()
                    .enumerate()
                    .map(|(n, i)| (i.key.clone(), lead + n))
                    .collect()
            })
            .unwrap_or_default();
        // The rows with text to select: what the rows draw (`row_text`), less the one whose editor stands in its body.
        let editing =
            |key: &str, cx: &gpui::App| ui.is_some_and(|ui| ui.read(cx).editing.contains_key(key));
        let mut select = Vec::new();
        // One handle per `#channel` link of each readable row, made on first use and kept while the row is in the pane.
        let mut pills = std::collections::HashMap::new();
        let mut spoiler_handles = std::collections::HashMap::new();
        for i in data
            .iter()
            .flat_map(|d| d.root.iter().chain(d.replies.iter()))
        {
            if !keys.contains(&i.key) {
                continue;
            }
            let revealed = revealed_of(Some(thread), &i.key, cx);
            let (kind, body, links, spoilers) =
                row_text_spoilers(i, ctx, Some(thread), &SpoilerMode::Reveal(&revealed));
            if !editing(&i.key, cx) && copyable(kind, &body) {
                select.push(i.key.clone());
            }
            if !links.is_empty() {
                let mut handles = self.pill_focus.remove(&i.key).unwrap_or_default();
                handles.resize_with(links.len(), || cx.focus_handle());
                pills.insert(i.key.clone(), handles);
            }
            if !spoilers.is_empty() {
                let mut handles = self.spoiler_focus.remove(&i.key).unwrap_or_default();
                handles.resize_with(spoilers.len(), || cx.focus_handle());
                spoiler_handles.insert(i.key.clone(), handles);
            }
        }
        self.pill_focus = pills.clone();
        self.spoiler_focus = spoiler_handles.clone();
        PaneRows {
            pills: Rc::new(pills),
            spoilers: Rc::new(spoiler_handles),
            order: Rc::new(order),
            select: Rc::new(select),
            stop,
            scroll: self.scroll.clone(),
            at: Rc::new(at),
        }
    }

    /// Closes the pane's open row menu and gives its row the focus again; `false` when no pane row menu is open.
    fn close_row_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ui) = crate::screens::messages::ui::handle(window, cx) else {
            return false;
        };
        let open = ui.update(cx, |u, cx| {
            let held = u
                .row_menu
                .as_ref()
                .is_some_and(|m| matches!(m.pane, Pane::Thread(_)));
            if held {
                cx.notify();
                u.row_menu.take()
            } else {
                None
            }
        });
        let Some(open) = open else {
            return false;
        };
        if let Some(handle) = self.row_focus.get(&open.row) {
            window.focus(handle, cx);
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        item: &TimelineItem,
        spaced: bool,
        // The thread the pane shows (the root's id, also for the root row): where a poll must be held to be drawn.
        thread: Option<MessageId>,
        ctx: &crate::slots::SlotCx,
        rows: &PaneRows,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> gpui::AnyElement {
        // T15: a blocked person's reply is one line, "Blocked message — show", until it is shown in this pane.
        let ui = crate::screens::messages::ui::handle(window, cx);
        if hidden_as_blocked(ctx, item, ui.as_ref(), cx)
            && let Some(ui) = ui
        {
            let reveal_key = format!("{THREAD_REVEAL}{}", item.key);
            return collapsed_row(item, spaced, ui, reveal_key, window, cx);
        }
        let author = author_of(ctx, item);
        let bot = is_bot_row(ctx, item);
        let gone = |user| crate::screens::dms::names::is_gone_in(&ctx.state, ctx.channel, user);
        let revealed = revealed_of(thread, &item.key, cx);
        let (kind, body, links, spoilers) =
            row_text_spoilers(item, ctx, thread, &SpoilerMode::Reveal(&revealed));
        let spoken_body = body.clone();
        let time = time_of(item.ts, ctx.clock);
        let spoken = crate::screens::timeline::spoken_row(&author, &time, &body);
        let members = crate::screens::timeline::author_book_in(&ctx.state, ctx.community);
        let spoken = crate::screens::timeline::with_origin(&ctx.state, &members, item, spoken);
        // The pane's width as drawn (the aside's): the rows wrap their bodies in it, and so does their text map.
        let pane_width = crate::screens::threads::pane_width(window, cx);
        // Task 11: a row with text to select draws the selection behind its body, records where its glyphs are and takes
        // the press that starts a selection (in the pane's own `Pane::Thread`, never the log's).
        if let Some(ui) = &ui {
            ui.update(cx, |u, cx| u.settle_edit(ctx, item, window, cx));
        }
        let editing_here = ui
            .as_ref()
            .is_some_and(|ui| ui.read(cx).editing.contains_key(&item.key));
        let selectable = rows.select.contains(&item.key);
        let pillar = (!links.is_empty() || !spoilers.is_empty()) && !editing_here;
        let underlay = match (&ui, thread, ctx.channel) {
            (Some(ui), Some(root), Some(channel)) if selectable || pillar => {
                let map = Rc::new(TextMap::paragraph(
                    &body,
                    thread_row::BODY_SIZE,
                    thread_row::body_line(),
                    thread_row::body_width(pane_width),
                ));
                let selection = selectable.then(|| {
                    let pane = Pane::Thread(root);
                    let range = ui
                        .read(cx)
                        .selection
                        .as_ref()
                        .filter(|s| s.pane == pane && !s.is_empty())
                        .and_then(|s| s.range_in(&item.key, &rows.select, map.chars));
                    selection::underlay(
                        ui,
                        channel,
                        pane,
                        &item.key,
                        map.clone(),
                        crate::screens::messages::ui::RowMemo::body_print(item),
                        range,
                        gpui_component::Theme::global(cx).selection,
                        cx,
                    )
                });
                // Above the selection's press area, so a press on a name is the pill's.
                let stop = rows.stop.as_deref() == Some(item.key.as_str());
                let mut pills = if pillar {
                    super::pills::channel_pills(
                        ui,
                        &item.key,
                        &map,
                        &links,
                        rows.pills.get(&item.key).map_or(&[][..], Vec::as_slice),
                        stop,
                        ctx.community,
                    )
                } else {
                    Vec::new()
                };
                if pillar {
                    pills.extend(super::pills::spoiler_pills(
                        ui,
                        &item.key,
                        &reveal_key(thread, &item.key),
                        rows.handle(&item.key),
                        &map,
                        &spoilers,
                        rows.spoilers.get(&item.key).map_or(&[][..], Vec::as_slice),
                        stop,
                    ));
                }
                Some(
                    div()
                        .size_full()
                        .relative()
                        .children(selection)
                        .children(pills)
                        .into_any_element(),
                )
            }
            _ => None,
        };
        let mut row = ThreadRow::new(
            SharedString::from(format!("thread-row-{}", item.key)),
            author,
            time,
            body,
            pane_width,
        )
        // ThreadView.tsx passes no `grouped` to MessageItem: every thread message keeps its avatar and head.
        .spaced(spaced)
        .kind(kind)
        .bot(bot)
        .gone(!bot && item.sender_user.is_some_and(gone));
        if let Some(underlay) = underlay {
            row = row.underlay(underlay);
        }
        // A Bot's poll post has its card under the body (MessageItem mounts `PollCard` in a thread as in the log).
        let column = dilla_desktop_ui::components::threads::thread_row::body_width(pane_width);
        let poll =
            crate::screens::commands::poll_card_in_width(item, ctx, thread, column, window, cx);
        // The reactions under it (and the open grid), wrapped in the pane's text column.
        let reactions =
            crate::screens::reactions::thread_reaction_bar(item, ctx, column, window, cx);
        // A change that waits or was refused, and a reply that was not sent: the log's own lines.
        let state = crate::screens::messages::send_state::send_state(item, ctx, column);
        // The row's own gap sits above the first part, so that part is the slot and the next ones follow it.
        let mut parts = [poll, reactions, state].into_iter().flatten();
        if let Some(first) = parts.next() {
            let (element, height) = crate::slots::stack_after(Some(first), parts);
            row = row.extra(element, height);
        }
        // Task 28 item 12: the message being edited shows the messages area's editor in its body's place.
        let editing = ui.as_ref().and_then(|ui| {
            let e = ui.read(cx).editing.get(&item.key)?;
            Some((e.open(cx), ui))
        });
        if let Some((open, ui)) = editing {
            let width = dilla_desktop_ui::components::threads::thread_row::body_width(pane_width);
            row = row.replace_body(crate::screens::messages::editor::editor(
                &item.key, &open, ui, width, window, cx,
            ));
        }
        // The row is a focusable article (the pane's one roving stop) with a context menu; the log's own surface must
        // exist first (a frame before it is drawn leaves the plain row).
        let (Some(ui), Some(handle), Some(root)) = (ui, rows.handle(&item.key), thread) else {
            return row.into_any_element();
        };
        let focused_in = handle.contains_focused(window, cx);
        let ring =
            crate::screens::timeline::shows_ring(focused_in, ui.read(cx).pane_keyboard_focus);
        ui.update(cx, |u, _| {
            if ring {
                u.pane_ringed = Some(item.key.clone());
            } else if u.pane_ringed.as_deref() == Some(item.key.as_str()) {
                u.pane_ringed = None;
            }
        });
        let actions = pane_actions(item, ctx, thread);
        let offers = copyable(kind, &spoken_body) || !actions.is_empty();
        let group = SharedString::from(format!("thread-row-group-{}", item.key));
        // MessageRow's hover toolbar, at the row's top right: Mark unread, then Edit and Delete of the own message, or
        // Remove for everyone of another person's. It is shown while the row is hovered or holds the focus, and Tab
        // reaches its buttons only then, so the keyboard walks past a toolbar nobody sees.
        let toolbar = ctx.channel.filter(|_| !actions.is_empty()).map(|channel| {
            let mut toolbar = div().absolute().top_0().right_0().flex().gap(px(TOOL_GAP));
            toolbar = if focused_in {
                toolbar
            } else {
                toolbar
                    .invisible()
                    .group_hover(group.clone(), |s| s.visible())
            };
            // First, so the other buttons keep their places.
            if actions.contains(&crate::screens::messages::actions::MARK_UNREAD) {
                let (ctx, item) = (ctx.clone(), item.clone());
                toolbar = toolbar.child(tool(
                    format!("thread-mark-unread-{}", item.key),
                    IconButton::new(
                        SharedString::from(format!("thread-mark-unread-{}", item.key)),
                        IconName::Eye,
                        t("shell.message.markUnread"),
                    )
                    .size(IconButtonSize::S28)
                    .tab_stop(focused_in)
                    .on_click(move |_, window, cx| mark_unread_row(&ctx, root, &item, window, cx)),
                ));
            }
            if actions.contains(&"edit") {
                let (edit_item, delete_item, edit_ctx) = (item.clone(), item.clone(), ctx.clone());
                let (edit, delete) = (
                    format!("thread-edit-{}", item.key),
                    format!("thread-delete-{}", item.key),
                );
                toolbar = toolbar
                    .child(tool(
                        edit.clone(),
                        IconButton::new(
                            SharedString::from(edit),
                            IconName::Pencil,
                            t("shell.message.edit"),
                        )
                        .size(IconButtonSize::S28)
                        .tab_stop(focused_in)
                        .on_click(move |_, window, cx| edit_row(&edit_ctx, &edit_item, window, cx)),
                    ))
                    .child(tool(
                        delete.clone(),
                        IconButton::new(
                            SharedString::from(delete),
                            IconName::Trash2,
                            t("shell.message.delete"),
                        )
                        .size(IconButtonSize::S28)
                        .tab_stop(focused_in)
                        .on_click(move |_, window, cx| {
                            delete_row(channel, &delete_item, window, cx)
                        }),
                    ));
            }
            if actions.contains(&crate::screens::messages::actions::MODERATE_REMOVE) {
                let (moderate_item, moderate_ctx) = (item.clone(), ctx.clone());
                let row = handle.clone();
                let moderate = format!("thread-moderate-{}", item.key);
                toolbar = toolbar.child(tool(
                    moderate.clone(),
                    IconButton::new(
                        SharedString::from(moderate),
                        IconName::Trash2,
                        t("shell.message.moderateRemove"),
                    )
                    .size(IconButtonSize::S28)
                    .tab_stop(focused_in)
                    .on_click(move |_, window, cx| {
                        crate::screens::messages::actions::ask_moderate_remove(
                            &moderate_ctx,
                            &moderate_item,
                            Some(row.clone()),
                            window,
                            cx,
                        )
                    }),
                ));
            }
            if actions.contains(&REACT) {
                let (react_ctx, react_item) = (ctx.clone(), item.clone());
                let react = format!("thread-react-{}", item.key);
                toolbar = toolbar.child(tool(
                    react.clone(),
                    IconButton::new(
                        SharedString::from(react),
                        IconName::SmilePlus,
                        t("shell.message.react"),
                    )
                    .size(IconButtonSize::S28)
                    .tab_stop(focused_in)
                    .on_click(move |_, window, cx| react_row(&react_ctx, &react_item, window, cx)),
                ));
            }
            // Over the body's first line: a press on a button is the button's, not a selection's.
            toolbar.child(selection::not_text(&ui, cx))
        });
        let selector = format!("thread-row-{}", item.key);
        let key = item.key.clone();
        let stop = rows.stop.as_deref() == Some(item.key.as_str());
        let geometry = ui.read(cx).geometry.clone();
        let mut wrapper = div()
            .id(SharedString::from(format!("{selector}-hover")))
            .debug_selector(move || selector.clone())
            .group(group)
            // MessageRow.tsx's `<article>`: named by its author, time and text.
            .a11y(Role::Article, spoken)
            .track_focus(&handle.clone().tab_stop(stop))
            .on_key_down(pane_keys(key.clone(), offers, root, rows, ui.clone()))
            .relative()
            .child(row)
            // The row's box in its `RowGeom` (its body recorded it first): the keyboard menu's anchor and the press's
            // rows. The spacing gap above it is between rows (Decision D5: the end of the row above).
            .child(
                gpui::canvas(
                    {
                        let key = key.clone();
                        let gap = if spaced {
                            px(thread_row::ROW_GAP)
                        } else {
                            gpui::Pixels::ZERO
                        };
                        move |bounds, _, _| {
                            let row = gpui::Bounds::from_corners(
                                bounds.origin + gpui::point(gpui::Pixels::ZERO, gap),
                                bounds.bottom_right(),
                            );
                            geometry
                                .borrow_mut()
                                .set_row_box(Pane::Thread(root), &key, row)
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        if ring {
            // MessageRow.css `:focus-visible`: the ring inside the row, under the gap that spaces it from the row above.
            let gap = if spaced {
                px(thread_row::ROW_GAP)
            } else {
                gpui::Pixels::ZERO
            };
            wrapper = wrapper.child(
                div()
                    .absolute()
                    .top(gap)
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .shadow(crate::screens::timeline::inset_ring()),
            );
        }
        if let Some(toolbar) = toolbar {
            wrapper = wrapper.child(toolbar);
        }
        if offers {
            // Right-click: the pointer's menu, with the focus on the row, so Copy and a closing menu return there.
            let (ui_menu, key_menu, focus) = (ui.clone(), key.clone(), handle.clone());
            wrapper = wrapper.on_mouse_down(MouseButton::Right, move |e, window, cx| {
                window.focus(&focus, cx);
                cx.stop_propagation();
                row_menu::open(
                    &ui_menu,
                    Pane::Thread(root),
                    &key_menu,
                    e.position,
                    false,
                    cx,
                );
            });
            let open_here = ui
                .read(cx)
                .row_menu
                .as_ref()
                .is_some_and(|m| m.pane == Pane::Thread(root) && m.row == item.key);
            if open_here
                && let Some(menu) = row_menu::menu(
                    &ui,
                    Pane::Thread(root),
                    &item.key,
                    super::pane_entries(item, ctx, thread),
                    Some(&handle),
                    cx,
                )
            {
                wrapper = wrapper.child(menu);
            }
        }
        wrapper.into_any_element()
    }
}

/// What a pane row says: how it is drawn and the text it shows (also what Copy text copies). A stored row's body is
/// [`thread_body`]; a pending or failed one's is its own; a note stands for a message that cannot be shown. A body's
/// mentions read as names, as a reply quote's do, while the rest of its text stays as written, as the log's body keeps it
/// (`messages::mentions::body_text`, not the preview's filter, which would split a joined emoji): the pane is plain text
/// (Ruling R38), so `@name` is text, not the log's chip. The row, its text map, its height and its copy text all read this
/// one string.
#[cfg(test)]
pub(super) fn row_text(
    item: &TimelineItem,
    ctx: &crate::slots::SlotCx,
    thread: Option<MessageId>,
) -> (ThreadRowKind, String) {
    let (kind, text, _) = row_text_links(item, ctx, thread);
    (kind, text)
}

/// [`row_text`] and the `#channel` names in it that open their channel (`mentions::body_text_links`). A note has none.
#[cfg(test)]
pub(super) fn row_text_links(
    item: &TimelineItem,
    ctx: &crate::slots::SlotCx,
    thread: Option<MessageId>,
) -> (ThreadRowKind, String, Vec<ChannelLink>) {
    let (kind, text, links, _) = row_text_spoilers(
        item,
        ctx,
        thread,
        &SpoilerMode::Reveal(&std::collections::HashSet::new()),
    );
    (kind, text, links)
}

/// The spoilers of row `key` this pane has revealed.
pub(super) fn revealed_of(
    thread: Option<MessageId>,
    key: &str,
    cx: &gpui::App,
) -> Rc<std::collections::HashSet<u16>> {
    cx.try_global::<crate::screens::messages::spoilers::Revealed>()
        .map(|r| r.of(&reveal_key(thread, key)))
        .unwrap_or_default()
}

/// The key the pane keeps a row's revealed spoilers under: the thread's and the message's, so a spoiler revealed in the
/// log, or in another thread, is not revealed here (a view's own reveal; never stored).
pub(super) fn reveal_key(thread: Option<MessageId>, key: &str) -> String {
    format!(
        "thread-{}-{key}",
        thread.map(|t| t.hex()).unwrap_or_default()
    )
}

/// [`row_text_links`] with the row's spoilers read as `mode` says, and where the hidden ones' words sit.
pub(super) fn row_text_spoilers(
    item: &TimelineItem,
    ctx: &crate::slots::SlotCx,
    thread: Option<MessageId>,
    mode: &SpoilerMode,
) -> (ThreadRowKind, String, Vec<ChannelLink>, Vec<SpoilerPill>) {
    let named = |body: &str| {
        crate::screens::messages::mentions::body_text_spoilers(
            &ctx.state,
            ctx.channel,
            ctx.community,
            body,
            mode,
        )
    };
    match item.state {
        TimelineItemState::Ok => {
            let (text, links, pills) = named(&thread_body(item, ctx, ctx.client.is_some(), thread));
            (ThreadRowKind::Ok, text, links, pills)
        }
        TimelineItemState::Pending => {
            let (text, links, pills) = named(&item.body);
            (ThreadRowKind::Pending, text, links, pills)
        }
        TimelineItemState::Failed => {
            let (text, links, pills) = named(&item.body);
            (ThreadRowKind::Failed, text, links, pills)
        }
        TimelineItemState::CannotRead => (
            ThreadRowKind::Note,
            t("shell.message.cannotRead").to_owned(),
            Vec::new(),
            Vec::new(),
        ),
        TimelineItemState::Deleted => (
            ThreadRowKind::Note,
            t(crate::screens::timeline::deleted_key(item)).to_owned(),
            Vec::new(),
            Vec::new(),
        ),
    }
}

/// Whether a row of `kind` showing `body` has text to copy (a note stands for a message that cannot be shown).
pub(super) fn copyable(kind: ThreadRowKind, body: &str) -> bool {
    kind != ThreadRowKind::Note && !body.trim().is_empty()
}

/// What a pane row's toolbar and menu offer: [`row_actions`] without Mark unread on the root row (it is no reply of the
/// thread). Both read it, so the toolbar and the menu never differ.
pub(super) fn pane_actions(
    item: &TimelineItem,
    ctx: &crate::slots::SlotCx,
    thread: Option<MessageId>,
) -> Vec<&'static str> {
    let bits = ctx.channel.and_then(|c| {
        dilla_client::features::moderation::bits_over_message(&ctx.state, c, item.sender_user)
    });
    let mut actions = row_actions(item, ctx.state.account.user_id, bits);
    if thread.is_some() && item.msg_id == thread {
        actions.retain(|a| *a != crate::screens::messages::actions::MARK_UNREAD);
    }
    actions
}

/// The pane's Mark unread on `item`, a reply of the thread `root`: the read marker of the thread goes to just before it.
pub(super) fn mark_unread_row(
    ctx: &crate::slots::SlotCx,
    root: MessageId,
    item: &TimelineItem,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if let (Some(client), Some(channel), Some(seq)) = (&ctx.client, ctx.channel, item.seq) {
        let done = client.threads().mark_unread(channel, root, seq);
        let id = window.window_handle().window_id();
        crate::screens::messages::actions::report_when_done(id, done, cx);
    }
}

/// Whether the pane shows `item` as the one line "Blocked message — show" (a blocked person's, not shown yet).
fn hidden_as_blocked(
    ctx: &crate::slots::SlotCx,
    item: &TimelineItem,
    ui: Option<&Entity<crate::screens::messages::ui::MessageUi>>,
    cx: &gpui::App,
) -> bool {
    crate::screens::timeline::from_blocked(&ctx.state, item)
        && ui.is_none_or(|ui| {
            !ui.read(cx)
                .revealed
                .contains(&format!("{THREAD_REVEAL}{}", item.key))
        })
}

/// The pane's rows as one roving tab stop: each readable row's focus handle in the pane's order (the root, then the
/// replies), which of them the Tab key reaches, and where the replies sit in the scroll.
struct PaneRows {
    order: Rc<Vec<(String, FocusHandle)>>,
    /// The rows that hold text to select, in the pane's order (Task 11, the pane's `PaneGeom.order`): the readable rows
    /// less a note, an empty body and the row being edited (Decision D1).
    select: Rc<Vec<String>>,
    /// The focus handles of each row's `#channel` pills, one per link, by the row's key.
    pills: Rc<std::collections::HashMap<String, Vec<FocusHandle>>>,
    /// The focus handles of each row's hidden spoilers, one per spoiler, by the row's key.
    spoilers: Rc<std::collections::HashMap<String, Vec<FocusHandle>>>,
    /// The row that is the one tab stop: the one last focused, else the newest reply, else the root.
    stop: Option<String>,
    scroll: ScrollHandle,
    /// Each reply's child index in the replies' scroll, to bring it into view when the arrows land on it.
    at: Rc<std::collections::HashMap<String, usize>>,
}

impl PaneRows {
    fn handle(&self, key: &str) -> Option<FocusHandle> {
        self.order
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, h)| h.clone())
    }
}

/// Key handling of pane row `key` (Up, Down, Home and End over the pane's rows from the focused one, and the menu key):
/// Shift+F10 or Menu opens the row's context menu at the row's bounds when `offers`.
fn pane_keys(
    key: String,
    offers: bool,
    root: MessageId,
    rows: &PaneRows,
    ui: Entity<crate::screens::messages::ui::MessageUi>,
) -> impl Fn(&gpui::KeyDownEvent, &mut Window, &mut gpui::App) + 'static {
    let (order, scroll, at) = (rows.order.clone(), rows.scroll.clone(), rows.at.clone());
    move |event, window, cx| {
        let k = &event.keystroke;
        let m = &k.modifiers;
        if offers
            && dilla_desktop_ui::roving::opens_context_menu(k)
            && !(m.alt || m.control || m.platform)
        {
            cx.stop_propagation();
            let place = ui
                .read(cx)
                .geometry
                .borrow()
                .row(Pane::Thread(root), &key)
                .map(|r| r.row)
                .map_or_else(
                    || window.mouse_position(),
                    crate::screens::channel_list::keyboard_menu_at,
                );
            row_menu::open(&ui, Pane::Thread(root), &key, place, true, cx);
            return;
        }
        if m.alt || m.control || m.platform || m.shift || m.function {
            return;
        }
        let Some(from) = order.iter().position(|(o, _)| *o == key) else {
            return;
        };
        // Only the row itself navigates: a key on one of its toolbar buttons is the button's.
        if !order[from].1.is_focused(window) {
            return;
        }
        let Some(to) = crate::screens::timeline::arrow_target(k.key.as_str(), from, order.len())
        else {
            return;
        };
        cx.stop_propagation();
        let (next, handle) = &order[to];
        if let Some(ix) = at.get(next) {
            scroll.scroll_to_item(*ix);
        }
        window.focus(handle, cx);
    }
}

/// The pane's shown blocked messages go with its view (a thread closing or another opening).
pub(super) fn forget_revealed(window: &Window, cx: &mut gpui::App) {
    if let Some(ui) = crate::screens::messages::ui::handle(window, cx) {
        ui.update(cx, |u, _| {
            u.revealed.retain(|k| !k.starts_with(THREAD_REVEAL));
        });
    }
}

/// A selection in the thread pane goes when the pane closes (Ruling R27): the close action, and the shell's draw that
/// finds no thread open (any other close). The log's selection stays.
pub(super) fn forget_selection(window: &Window, cx: &mut gpui::App) {
    if let Some(ui) = crate::screens::messages::ui::handle(window, cx) {
        ui.update(cx, |u, cx| {
            if u.selection
                .as_ref()
                .is_some_and(|s| matches!(s.pane, Pane::Thread(_)))
            {
                u.selection = None;
                u.drag_at = None;
                cx.notify();
            }
        });
    }
}

/// The pane's message area (the root, the rule and the replies) as a selection surface, Task 11: it records the pane's
/// `PaneGeom` (its box, the replies' `scroll` for a drag's autoscroll, the text rows `select` in order), adds the window's
/// drag tracker and press clearer (one each a window, shared with the log), and copies a non-empty selection of the
/// thread `root` on `CopySelection` (Ctrl/Cmd+C, the row menu's Copy); with none, the action goes on.
fn selection_area(
    area: gpui::Div,
    ui: &Entity<crate::screens::messages::ui::MessageUi>,
    geometry: Rc<std::cell::RefCell<selection::Geometry>>,
    root: MessageId,
    scroll: ScrollHandle,
    select: Rc<Vec<String>>,
    ctx: crate::slots::SlotCx,
) -> gpui::Div {
    let pane = Pane::Thread(root);
    let order = select.clone();
    let recorder = gpui::canvas(
        move |bounds, _, _| {
            geometry.borrow_mut().panes.push(selection::PaneGeom {
                pane,
                bounds,
                scroll,
                order,
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    // Ctrl/Cmd+C and the row menu's Copy (`CopySelection`), and the macOS Edit menu's Copy (`input::Copy`, R35 and R41):
    // one copy of the pane's selection; with none, the action goes on.
    let copy: row_menu::Run = {
        let ui = ui.clone();
        Rc::new(move |window, cx| {
            let text = ui
                .read(cx)
                .selection
                .as_ref()
                .filter(|s| s.pane == pane)
                .and_then(|s| pane_selection_text(s, &select, &ctx, root, cx));
            match text {
                Some(text) => selection::copy_and_announce(text, window, cx),
                None => cx.propagate(),
            }
        })
    };
    let edit_copy = copy.clone();
    area.relative()
        .child(recorder)
        .child(selection::drag_tracker(ui))
        .child(selection::press_clearer(ui))
        .on_action(move |_: &crate::screens::timeline::CopySelection, window, cx| copy(window, cx))
        .on_action(move |_: &gpui_component::input::Copy, window, cx| edit_copy(window, cx))
}

/// The pane's selection text (Decision D1, R4: the log's assembly, [`selection::selection_copy`]): the rows of `order`
/// (the root, then the replies) the selection spans, each with its author, time, day and the text it draws
/// ([`super::pane_copy_text`], the raw body: the pane draws plain text, R38; a spoiler it has not revealed is the word);
/// a note row is left out.
fn pane_selection_text(
    sel: &LogSelection,
    order: &[String],
    ctx: &crate::slots::SlotCx,
    root: MessageId,
    cx: &gpui::App,
) -> Option<String> {
    let data = ctx.state.threads.threads.get(&root)?;
    selection::selection_copy(sel, order, |key| {
        let item = data
            .root
            .iter()
            .chain(data.replies.iter())
            .find(|i| i.key == key)?;
        Some(selection::RowSource {
            author: author_of(ctx, item),
            when: time_of(item.ts, ctx.clock),
            day: crate::screens::timeline::day_label(item.ts, ctx.clock),
            text: super::pane_copy_text(
                item,
                ctx,
                Some(root),
                &revealed_of(Some(root), &item.key, cx),
            )?,
        })
    })
}

/// The prefix of a thread row's key in `MessageUi::revealed`, so showing a blocked message in the pane does not show it in
/// the channel's log, and the pane forgets them when its thread closes.
pub(super) const THREAD_REVEAL: &str = "thread:";

/// A blocked person's thread row (T15): the one line `block.collapsed`; a press or Enter shows it.
fn collapsed_row(
    item: &TimelineItem,
    spaced: bool,
    ui: Entity<crate::screens::messages::ui::MessageUi>,
    reveal_key: String,
    window: &mut Window,
    cx: &mut gpui::App,
) -> gpui::AnyElement {
    let show = move |window: &mut Window, cx: &mut gpui::App| {
        ui.update(cx, |u, cx| {
            u.revealed.insert(reveal_key.clone());
            cx.notify();
        });
        window.refresh();
    };
    let id = format!("thread-row-{}", item.key);
    collapsed_line(id, thread_row::THREAD, spaced, Rc::new(show), window, cx)
}

/// What a press does.
pub(crate) type Act = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

/// The line `block.collapsed` in the place of what a blocked person wrote, under the avatars' column: a button that says
/// nothing of the text or of who wrote it. `show` is its press.
pub(crate) fn collapsed_line(
    id: String,
    sizes: thread_row::RowSizes,
    spaced: bool,
    show: Act,
    window: &mut Window,
    cx: &mut gpui::App,
) -> gpui::AnyElement {
    let handle = window
        .use_keyed_state(format!("collapsed-focus-{id}"), cx, |_, cx| {
            cx.focus_handle().tab_stop(true)
        })
        .read(cx)
        .clone();
    let on_key = show.clone();
    let selector = id.clone();
    let mut row = div()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .a11y(Role::Button, t("block.collapsed"))
        .track_focus(&handle)
        .cursor_pointer()
        .flex()
        .gap(px(sizes.column_gap))
        .min_w_0()
        .focus_visible(|s| s.bg(color::BG_3))
        .on_click(move |_, window, cx| show(window, cx))
        .on_key_down(move |e: &gpui::KeyDownEvent, window, cx| {
            if matches!(e.keystroke.key.as_str(), "enter" | "space")
                && !e.keystroke.modifiers.modified()
            {
                cx.stop_propagation();
                on_key(window, cx);
            }
        })
        .child(div().w(px(sizes.avatar)).flex_none())
        .child(line(
            t("block.collapsed"),
            text::SM,
            line_height(text::SM, 1.5),
            color::FG_3,
        ));
    if spaced {
        row = row.mt(px(sizes.row_gap));
    }
    row.into_any_element()
}

/// Whether a thread row is the community Bot's: the tag and the Bot's tone need the credential's claim and a Bot member row both
/// (MessageItem `item.bot && isCommunityBot`).
pub(super) fn is_bot_row(ctx: &crate::slots::SlotCx, item: &TimelineItem) -> bool {
    let members = ctx
        .community
        .and_then(|c| ctx.state.members.get(&c))
        .map_or(&[][..], Vec::as_slice);
    crate::screens::timeline::is_community_bot(members, item)
}

/// What a thread message's body reads (MessageItem.tsx `displayBody`): a poll post is its `{name} asked:` line, nothing while
/// its card is being verified, or its own text without the marker line; any other message, and any state but Ok, is as it
/// was. `live` is whether a client is running. The times in the fallback are in the zone of the log's (UTC under a
/// frozen fixture clock).
pub fn thread_body(
    item: &TimelineItem,
    ctx: &crate::slots::SlotCx,
    live: bool,
    thread: Option<MessageId>,
) -> String {
    if item.state != TimelineItemState::Ok {
        return item.body.clone();
    }
    let zone = crate::screens::timeline::zone_for(ctx.clock);
    match crate::screens::timeline::poll_body_in(
        item,
        &ctx.state,
        ctx.community,
        live,
        &zone,
        thread,
    ) {
        crate::screens::timeline::PollBody::Asked(s) => tf("poll.asked", &[("name", s.as_str())]),
        crate::screens::timeline::PollBody::Pending => String::new(),
        crate::screens::timeline::PollBody::Fallback(s) => s,
        crate::screens::timeline::PollBody::NoMarker => item.body.clone(),
    }
}

/// `ctx` aimed at `open`'s conversation: its channel, and the server that channel is in (a DM's thread has none). The pane
/// is drawn only beside its own channel ([`super::open_of`]), so this is the shown server too; the community is still read
/// from the thread's channel, so no command of the thread is planned or run under another server's roles and Bots. A
/// channel the state does not list (a fixture's) keeps the view's.
pub(super) fn at_thread(ctx: &crate::slots::SlotCx, open: OpenThread) -> crate::slots::SlotCx {
    let community = if ctx.state.dms.get(open.channel).is_some() {
        None
    } else {
        ctx.state
            .channel(open.channel)
            .map(|c| c.community_id)
            .or(ctx.community)
    };
    crate::slots::SlotCx {
        channel: Some(open.channel),
        community,
        ..ctx.clone()
    }
}

impl Render for PaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        let Some(ctx) = current(self.window, cx) else {
            return div().into_any_element();
        };
        let Some(open) = open_of(&ctx, cx) else {
            return div().into_any_element();
        };
        self.settle_draft(open, window, cx);
        self.reopen(open, window, cx);
        // A thread opened from the list: the row that held the focus is gone, so the focus moves to the pane's close button
        // (the first stop, from which Escape closes the thread back to the list).
        if std::mem::take(&mut super::per_window(self.window, cx).pane_focus) {
            window.focus(&self.close_focus, cx);
        }
        // The rows' actions act on the thread's channel and its server.
        let ctx = at_thread(&ctx, open);
        let data = ctx
            .state
            .threads
            .threads
            .get(&open.root)
            .filter(|d| d.channel == open.channel);
        let unread_at = unread_of(&ctx.state, open);
        // The pane's rows are one roving tab stop; their focus-in latches the keyboard-only ring (Ruling R7, R23).
        let ui = crate::screens::messages::ui::handle(window, cx);
        // The replies' children are the "load earlier" button, the note, then the replies.
        let lead = usize::from(earlier_shown(data, self.loading_earlier).is_some())
            + usize::from(data.is_some_and(|d| d.replies.is_empty()));
        let rows = self.pane_rows(data, lead, open.root, &ctx, ui.as_ref(), window, cx);
        if !self.latched
            && let Some(ui) = &ui
        {
            self.latched = true;
            let focus = self.rows_focus.clone();
            ui.update(cx, |u, cx| {
                u.latch_on_focus_in(&focus, |u| &mut u.pane_keyboard_focus, window, cx)
            });
        }
        // Task 11 (Decision D7): a pane selection of another thread (the pane switched), or one whose endpoint row left the
        // pane's text rows or changed its body (an edit, a delete), goes before any row is drawn. A close clears it in
        // the close itself ([`forget_selection`]): a closed pane draws nothing.
        let pane_select = rows.select.clone();
        if let Some(ui) = &ui {
            let items: Vec<&TimelineItem> = data
                .map(|d| d.root.iter().chain(d.replies.iter()).collect())
                .unwrap_or_default();
            ui.update(cx, |u, _| {
                let stale = u.selection.as_ref().is_some_and(|s| match s.pane {
                    Pane::Thread(r) => {
                        r != open.root
                            || s.ordered(&pane_select).is_none()
                            || s.prints_changed(|k| {
                                items
                                    .iter()
                                    .find(|i| i.key == k)
                                    .map(|i| crate::screens::messages::ui::RowMemo::body_print(i))
                            })
                    }
                    Pane::Log => false,
                });
                if stale {
                    u.selection = None;
                    u.drag_at = None;
                }
            });
        }
        let unread = ctx
            .state
            .threads
            .summary(open.channel, open.root)
            .map_or(0, |s| s.unread);
        // The header's count: the replies of others after the thread's own marker (held while the pane is open after a
        // "mark unread").
        let sub = ctx.state.channel(open.channel).map(|c| {
            let mut sub = format!("#{}", c.name);
            if unread > 0 {
                sub.push_str(" · ");
                sub.push_str(&tf("activity.newCount", &[("n", &unread.to_string())]));
            }
            sub
        });
        // Task 36c: the pane's log mounts per thread (Shell.tsx:2257 `key={rootMsgId}`) and fades in with a 6px rise
        // (MessageLog.css:3-4); its replies rise in (`d-up`), the first paint's last 20 staggered. What lives in the rows
        // (cards, chips, voters), the root's included, enters again with a new mount, in this window only.
        let window_id = window.window_handle().window_id();
        dilla_desktop_ui::motion::set_scope(cx, window_id, THREAD_SCOPE);
        if self.log.remounts(open.root) {
            dilla_desktop_ui::motion::remount_log(cx, window_id, THREAD_SCOPE);
            forget_revealed(window, cx);
        }
        // What came back from the history backup and what was shared, over the root and the replies.
        let held: Vec<&TimelineItem> = data
            .map(|d| d.root.iter().chain(&d.replies).collect())
            .unwrap_or_default();
        let members = crate::screens::timeline::author_book_in(&ctx.state, ctx.community);
        let mut lines = restored::pane_lines(&held, |item| {
            crate::screens::timeline::shared_name(&ctx.state, &members, item)
        });
        let first = usize::from(data.is_some_and(|d| d.root.is_some()));
        let root = data.map(|d| match &d.root {
            // The web passes the root's id for the root row too (ThreadView `rootMsgId`): a channel poll that is a thread's root
            // is no card in the pane, its record is the log's.
            Some(root) => {
                let row = self.row(root, false, Some(open.root), &ctx, &rows, window, cx);
                restored::over_row(std::mem::take(&mut lines[0]), row)
            }
            None => line(
                t("thread.rootMissing"),
                text::SM,
                line_height(text::SM, 1.5),
                color::FG_3,
            )
            .into_any_element(),
        });
        let mut replies: Vec<_> = data
            .map(|d| {
                d.replies
                    .iter()
                    .enumerate()
                    .map(|(n, item)| {
                        let row = self.row(item, n > 0, Some(open.root), &ctx, &rows, window, cx);
                        let row = if unread_at == UnreadAt::Row(n) {
                            new_divider(row)
                        } else {
                            row
                        };
                        restored::over_row(std::mem::take(&mut lines[first + n]), row)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut enter_keys: Vec<String> = data
            .map(|d| d.replies.iter().map(|i| i.key.clone()).collect())
            .unwrap_or_default();
        // The thread's private results (a command's answer, only this device shows it) come after its replies
        // (ThreadView.tsx:243-244), in the log's width: the pane less the rows' 14px sides.
        let result_width = crate::screens::threads::pane_width(window, cx) - 2.0 * thread_row::SIDE;
        let privates = crate::screens::commands::private_results_in(
            &ctx,
            Some(open.root),
            result_width,
            window,
            cx,
        );
        // The rows are built: what is drawn after them is in no log.
        dilla_desktop_ui::motion::end_scope(cx);
        enter_keys.extend((0..privates.len()).map(|n| format!("private-{n}")));
        replies.extend(privates.into_iter().map(|(row, height)| {
            div()
                .w(px(result_width))
                .h(px(height))
                .child(row)
                .into_any_element()
        }));
        let now = cx.background_executor().now();
        let entering = self
            .log
            .enter(open.root, &enter_keys, now, cx.reduce_motion());
        if entering.running {
            window.request_animation_frame();
        }
        let replies: Vec<gpui::AnyElement> = replies
            .into_iter()
            .zip(&enter_keys)
            .map(|(row, key)| match self.log.of(key, now) {
                Some((elapsed, delay)) if !cx.reduce_motion() => {
                    // MessageRow.css:8, as in the channel's log.
                    dilla_desktop_ui::motion::rise_style(
                        div().child(row),
                        elapsed,
                        delay,
                        dilla_desktop_ui::tokens::motion::ENTER,
                        dilla_desktop_ui::tokens::motion::EASE_OUT,
                    )
                    .into_any_element()
                }
                _ => row,
            })
            .collect();
        // Fix round 2 of the web: the rule counts the thread's replies (the root's summary), not only those read so far.
        let count = data.map_or(0, |d| d.count.max(d.replies.len() as u32));
        let rule = match count {
            0 => None,
            1 => Some(t("thread.summary.one").to_owned()),
            n => Some(tf("thread.summary.other", &[("count", &n.to_string())])),
        };
        // MessageLog.css `.d-message-log__earlier`: the button's `margin-bottom: var(--group-gap)`, the window's density.
        let earlier_gap = dilla_desktop_ui::metrics::Density::of(window, cx).group_gap();
        let earlier = earlier_shown(data, self.loading_earlier).map(|enabled| {
            let this = cx.entity();
            let window_id = self.window;
            let client = ctx.client.clone();
            div()
                .w_full()
                .flex()
                .justify_center()
                .pb(earlier_gap)
                .child(tracked_box(
                    "thread-earlier",
                    Button::new("thread-earlier", t("shell.log.earlier"))
                        .variant(ButtonVariant::Ghost)
                        .disabled(!enabled)
                        .on_click(move |_, _, cx| {
                            let Some(client) = client.clone() else {
                                return;
                            };
                            this.update(cx, |this, cx| {
                                this.loading_earlier = true;
                                cx.notify();
                            });
                            let answer = client.threads().load_earlier();
                            let this = this.clone();
                            cx.spawn(async move |cx| {
                                let failed = match answer.await {
                                    Ok(Ok(())) => None,
                                    Ok(Err(dilla_client::ClientError::Sync(code))) => Some(code),
                                    Ok(Err(_)) => Some("E_NETWORK".to_owned()),
                                    Err(_) => Some("E_STOPPED".to_owned()),
                                };
                                cx.update(|cx| {
                                    this.update(cx, |this, cx| {
                                        this.loading_earlier = false;
                                        cx.notify();
                                    });
                                    if let Some(code) = failed {
                                        dilla_desktop_ui::components::toast::show_error_toast_in(
                                            Some(window_id),
                                            tf("shell.banner.commandError", &[("code", &code)]),
                                            cx,
                                        );
                                    }
                                });
                            })
                            .detach();
                        }),
                ))
                .into_any_element()
        });
        let empty = data
            .is_some_and(|d| d.replies.is_empty())
            .then(|| t("thread.noReplies"));
        // The replies' children are the "load earlier" button, the note, then the replies: the divider's reply is this far in.
        let lead = usize::from(earlier.is_some()) + usize::from(empty.is_some());
        if std::mem::take(&mut self.jump_unread)
            && let UnreadAt::Row(n) = unread_at
        {
            self.scroll.scroll_to_top_of_item(lead + n);
        }
        // "Jump to first unread" shows while the divider's reply is above the replies' top edge.
        let out_of_view = match unread_at {
            UnreadAt::Row(n) => match self.scroll.bounds_for_item(lead + n) {
                Some(at) => at.top() < self.scroll.bounds().top(),
                // Not laid out yet: asked again next frame.
                None => {
                    window.request_animation_frame();
                    false
                }
            },
            // Every loaded reply is after the marker: the divider is further back, above everything the pane holds.
            UnreadAt::Earlier => self.scroll.offset().y < gpui::Pixels::ZERO,
            UnreadAt::None => false,
        };
        let pill = out_of_view.then(|| {
            let this = cx.entity();
            let window_id = self.window;
            let client = ctx.client.clone();
            let further = unread_at == UnreadAt::Earlier;
            tracked_box(
                "thread-jump-unread",
                Button::new("thread-jump-unread", t("messages.jumpUnread"))
                    .variant(ButtonVariant::Accent)
                    .on_click(move |_, _, cx| {
                        let Some(client) = client.clone().filter(|_| further) else {
                            this.update(cx, |this, cx| {
                                this.jump_unread = true;
                                cx.notify();
                            });
                            return;
                        };
                        // The divider is in replies not read yet: older pages are read until it is, or nothing is left.
                        let this = this.clone();
                        cx.spawn(async move |cx| {
                            let held = |client: &dilla_client::Client| {
                                client
                                    .state()
                                    .borrow()
                                    .threads
                                    .threads
                                    .get(&open.root)
                                    .map(|d| d.replies.len())
                            };
                            let found = crate::screens::messages::ui::reach_first_unread(
                                || match unread_of(&client.state().borrow(), open) {
                                    UnreadAt::Row(_) => {
                                        crate::screens::messages::ui::Look::Found(String::new())
                                    }
                                    UnreadAt::Earlier => {
                                        crate::screens::messages::ui::Look::Earlier
                                    }
                                    UnreadAt::None => crate::screens::messages::ui::Look::Nothing,
                                },
                                || {
                                    let before = held(&client);
                                    let answer = client.threads().load_earlier();
                                    let client = &client;
                                    async move {
                                        // A failed load says why; one that adds no replies ends the search.
                                        match crate::screens::messages::actions::failure_code(
                                            &answer.await,
                                        ) {
                                            Some(code) => Err(code),
                                            None => Ok(held(client) > before),
                                        }
                                    }
                                },
                            )
                            .await;
                            let failed = found.err();
                            cx.update(|cx| {
                                this.update(cx, |this, cx| {
                                    this.jump_unread = true;
                                    cx.notify();
                                });
                                crate::screens::messages::actions::report_failure(
                                    window_id, failed, cx,
                                );
                            });
                        })
                        .detach();
                    }),
            )
            .into_any_element()
        });
        let focus = self.focus_handle(cx);
        let focused = focus.is_focused(window);
        // ThreadView `blocked`: the viewer's own timeout in the community first (Shell.tsx `timeoutReason`), the channel's
        // bits, then the trust gate (the channel composer's pause, `composing::Blocked::Trust`).
        let value_empty = self.input.read(cx).value().is_empty();
        let block = thread_block(&ctx.state, open.channel, ctx.clock.now());
        let blocked = block.is_some();
        let placeholder = match block {
            Some(ThreadBlock::Composer(Blocked::TimedOut(expires))) => tf(
                "shell.composer.timedOut",
                &[(
                    "time",
                    &crate::screens::threads::time_of(expires, ctx.clock),
                )],
            ),
            Some(ThreadBlock::Composer(Blocked::Deleted)) => {
                t("shell.composer.accountDeleted").to_owned()
            }
            Some(ThreadBlock::CannotSend) => tf(
                "chperm.cannotSend",
                &[(
                    "name",
                    ctx.state
                        .channel(open.channel)
                        .map_or("", |c| c.name.as_str()),
                )],
            ),
            _ => t("thread.composer").to_owned(),
        };
        let here = crate::slots::SlotCx {
            channel: Some(open.channel),
            ..ctx.clone()
        };
        let waits = crate::screens::diagnostics::banner::sending_waits(&here, window, cx)
            .filter(|_| !blocked);
        let (placeholder, label) = match &waits {
            Some(node) => (
                tf("nav.link.unconfirmedField", &[("node", node)]),
                tf("nav.link.unconfirmedFieldLabel", &[("node", node)]),
            ),
            None => (placeholder, t("thread.composer").to_owned()),
        };
        // The trust gate's paused line under the box, as under the channel's composer.
        let paused = match block {
            Some(ThreadBlock::Composer(Blocked::Trust(key))) => Some(t(key)),
            // The field says it itself, until a draft stands in it.
            Some(ThreadBlock::Composer(Blocked::Deleted)) if !value_empty => {
                Some(t("shell.composer.accountDeleted"))
            }
            _ => None,
        };
        let paused_width =
            crate::screens::threads::pane_width(window, cx) - 2.0 * (thread_row::SIDE - 2.0);
        // Task 31: the command list over the composer and a picked command's chips in place of its field, while this
        // composer is the one that reported the draft. Only the command list is drawn here: the emoji grid of
        // `slots::composer_popup` belongs to the channel's composer.
        let popup = crate::screens::commands::picker(&ctx, &focus, window, cx);
        let mention_options = if popup.is_some() {
            Vec::new()
        } else {
            self.mention_lines(&ctx, open, window, cx)
        };
        let (chips_bar, chips) = match crate::slots::composer_chips(&ctx, &focus, window, cx) {
            Some(v) => (Some(v.bar), Some(v.row)),
            None => (None, None),
        };
        let field = crate::screens::composer::plain_field(
            crate::screens::composer::PlainField {
                id: "thread-composer",
                name: label.into(),
                placeholder: placeholder.into(),
                off: blocked,
            },
            &self.input,
            cx,
        );
        // `.d-thread-pane__composer .d-composer`: 8px 12px 12px around a --bg-3 box in the hairline, 8px corners; the accent
        // line while the field is focused; `.d-composer__row` 4px 4px 4px 10px, the accent `›` and no send button.
        let composer = div()
            .relative()
            .on_action(cx.listener(|_, _: &Enter, _, _| {}))
            // The mention list takes the arrows, Tab and Escape while it is open (composer.rs).
            // Escape is the pane's `ClosePane` binding: with the list open it closes the list, not the thread.
            .capture_action(cx.listener(|this, _: &super::keys::ClosePane, window, cx| {
                if this.mention_nav("escape", window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.mention_nav("up", window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.mention_nav("down", window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &FocusNext, window, cx| {
                if this.mention_nav("tab", window, cx) {
                    cx.stop_propagation();
                }
            }))
            .px(px(thread_row::SIDE - 2.0))
            .pt(px(COMPOSER_TOP))
            .pb(px(COMPOSER_BOTTOM))
            // The picked command's bar sits over the box, as in the channel's composer (ComposerArea.tsx `top`).
            .children(chips_bar)
            .child(composer_box(
                focused,
                !blocked,
                match chips {
                    // The textarea stays in the tree, empty-sized: it keeps the focus and its Enter sends the chips.
                    Some(chips) => div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .child(chips)
                        .child(div().w_0().h_0().overflow_hidden().child(field))
                        .into_any_element(),
                    None => field.into_any_element(),
                },
                None,
            ))
            .children(paused.map(|reason| {
                div()
                    .debug_selector(|| "thread-composer-paused".to_owned())
                    .mt(crate::screens::messages::css::len(4.))
                    .children(dilla_desktop_ui::text::paragraph(
                        reason,
                        text::SM,
                        dilla_desktop_ui::text::root_line_height(text::SM),
                        color::FG_2,
                        paused_width.max(1.0),
                    ))
            }))
            .children(popup.map(|popup| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_full()
                    .mb(px(POPUP_GAP))
                    .child(popup)
            }))
            // The channel composer's own list, with its probe and look, over this composer.
            .children((!mention_options.is_empty()).then(|| {
                div()
                    .absolute()
                    .left(px(thread_row::SIDE - 2.0))
                    .bottom_full()
                    .mb(px(POPUP_GAP))
                    .child(mention_list(
                        &mention_options,
                        self.mentions.shown(mention_options.len()),
                        self.window,
                        &at_thread(&ctx, open),
                        paused_width,
                        cx,
                    ))
                    .child(crate::screens::messages::probe(
                        crate::screens::composer::list_probe(&mention_options),
                    ))
            }))
            .into_any_element();
        let close_focus = self.close_focus.clone();
        let parts = PaneParts {
            title: t("thread.title").into(),
            sub: sub.map(Into::into),
            close_id: "thread-close".into(),
            close_label: t("thread.close").into(),
            on_close: Rc::new(|_, window, cx| close_thread(window, cx)),
            wrap_close: Some(Box::new(move |close| {
                tracked_focus("thread-close", &close_focus, close).into_any_element()
            })),
            close_focus: Some(self.close_focus.clone()),
            root,
            rule: rule.map(Into::into),
            replies,
            scroll: Some(self.scroll.clone()),
            pill,
            log_enter: entering.log,
            earlier,
            busy: self.loading_earlier,
            empty: empty.map(Into::into),
            composer,
            // The message area: the rows' key context, their focus container and the pane's input modality.
            area: Some(Box::new({
                let focus = self.rows_focus.clone();
                let (scroll, select, ctx) = (self.scroll.clone(), pane_select, ctx.clone());
                let ui = ui.clone().map(|u| {
                    let geometry = u.read(cx).geometry.clone();
                    (u, geometry)
                });
                move |area| {
                    let area = area.key_context("ThreadPaneLog").track_focus(&focus);
                    match ui {
                        Some((ui, geometry)) => {
                            let area =
                                crate::screens::messages::ui::latch_modality(area, &ui, |u| {
                                    &mut u.pane_keyboard_focus
                                });
                            selection_area(area, &ui, geometry, open.root, scroll, select, ctx)
                        }
                        None => area,
                    }
                }
            })),
        };
        let root_id = open.root;
        div()
            .key_context("ThreadPane")
            .on_action(
                cx.listener(move |this, _: &super::keys::ClosePane, window, cx| {
                    // Escape dismisses the topmost layer first (Ruling R40): an open row menu (the focus goes back to its
                    // row), then a selection in the pane (R28; the focus stays), then the thread.
                    if this.close_row_menu(window, cx) {
                        return;
                    }
                    // The pane's React grid is a layer of its own: Escape closes it and gives the row its focus back.
                    if crate::screens::reactions::picker::close_thread_grid(window, cx, true) {
                        return;
                    }
                    if let Some(ui) = crate::screens::messages::ui::handle(window, cx)
                        && selection::clear_in(&ui, Pane::Thread(root_id), cx)
                    {
                        window.refresh();
                        return;
                    }
                    close_thread(window, cx);
                }),
            )
            .h_full()
            .child(pane(parts))
            .child(crate::screens::messages::probe("thread-pane-box"))
            .into_any_element()
    }
}

/// The thread list's measures (a row of the activity list's kind: a dot slot, then two lines).
mod list_css {
    /// A row's padding, the unread dot and the gap after it.
    pub const PAD_X: f32 = 14.0;
    pub const PAD_Y: f32 = 10.0;
    pub const DOT: f32 = 6.0;
    pub const DOT_GAP: f32 = 8.0;
    /// Between a row's two lines.
    pub const LINE_GAP: f32 = 2.0;
    /// The most rows the core lists (`THREADS_SQL`).
    pub const ROWS: usize = 50;
}

/// The automation id of the list's `i`th row (`thread-list-row-<i>`): the ids are `'static`, so the few the core can list
/// are made once.
fn row_id(i: usize) -> &'static str {
    static IDS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    IDS.get_or_init(|| {
        (0..list_css::ROWS)
            .map(|i| &*Box::leak(format!("thread-list-row-{i}").into_boxed_str()))
            .collect()
    })
    .get(i)
    .copied()
    .unwrap_or("thread-list-row-more")
}

/// The thread list (the header's Threads button with no thread open): the channel's threads, latest reply first, inside the
/// thread pane's frame. Up and Down move between the rows (one roving tab stop), Enter or a click opens the thread, and
/// Escape closes the list and gives the button its focus back.
pub struct ListView {
    window: gpui::WindowId,
    close_focus: FocusHandle,
    scroll: ScrollHandle,
    /// Each row's focus handle, by root (kept while the row is listed).
    row_focus: std::collections::HashMap<MessageId, FocusHandle>,
    /// The row that held the focus last: the roving tab stop.
    active: Option<MessageId>,
}

impl ListView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            window: window.window_handle().window_id(),
            close_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            row_focus: Default::default(),
            active: None,
        }
    }

    /// Where the focus goes as the list draws: the row a closed thread came from, else (a list just opened) its first row,
    /// or its close button when there is none.
    ///
    /// `answered` says the read of the list has answered (a list with no rows is then empty, not still being read).
    fn place_focus(
        &mut self,
        roots: &[MessageId],
        answered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (back, first) = {
            let w = super::per_window(self.window, cx);
            (w.list_focus, w.list_focus_first)
        };
        let place = focus_place(back, first, roots, answered);
        if matches!(place, Place::Wait | Place::Nothing) {
            return;
        }
        let w = super::per_window(self.window, cx);
        w.list_focus = None;
        w.list_focus_first = false;
        match place {
            Place::Row(root) => {
                if let Some(handle) = self.row_focus.get(&root) {
                    self.active = Some(root);
                    window.focus(handle, cx);
                }
            }
            _ => window.focus(&self.close_focus, cx),
        }
    }
}

/// Where a list takes the focus as it draws.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// Nothing asked for it.
    Nothing,
    /// A row.
    Row(MessageId),
    /// The close button: the list is empty.
    Close,
    /// The list was opened before its read answered: the request is kept until its rows (or its emptiness) are known.
    Wait,
}

/// A closed thread's row (`back`) takes the focus, else (a list just opened, `first`) the first row. A row that is gone
/// falls back to the first, and a list with no rows to the close button once its read has answered.
pub(super) fn focus_place(
    back: Option<MessageId>,
    first: bool,
    roots: &[MessageId],
    answered: bool,
) -> Place {
    if back.is_none() && !first {
        return Place::Nothing;
    }
    if let Some(root) = back.filter(|r| roots.contains(r)) {
        return Place::Row(root);
    }
    match roots.first() {
        Some(root) => Place::Row(*root),
        None if answered => Place::Close,
        None => Place::Wait,
    }
}

impl Render for ListView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        let Some(ctx) = current(self.window, cx) else {
            return div().into_any_element();
        };
        let Some(channel) = ctx.channel else {
            return div().into_any_element();
        };
        let entries = ctx.state.threads.list_of(channel);
        let roots: Vec<MessageId> = entries.iter().map(|e| e.root).collect();
        self.row_focus.retain(|r, _| roots.contains(r));
        for root in &roots {
            self.row_focus
                .entry(*root)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        // The row that holds the focus is the roving stop; with none, the first.
        if let Some(held) = roots
            .iter()
            .find(|r| self.row_focus[*r].contains_focused(window, cx))
        {
            self.active = Some(*held);
        }
        let stop = self
            .active
            .filter(|a| roots.contains(a))
            .or_else(|| roots.first().copied());
        let answered = ctx.client.is_none() || ctx.state.threads.list.contains_key(&channel);
        self.place_focus(&roots, answered, window, cx);
        let rows: Vec<gpui::AnyElement> = entries
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let handle = self.row_focus[&entry.root]
                    .clone()
                    .tab_stop(stop == Some(entry.root));
                list_row(
                    i,
                    entry,
                    &roots,
                    &handle,
                    &self.row_focus,
                    &self.scroll,
                    &ctx,
                    channel,
                    crate::screens::threads::pane_width(window, cx),
                )
            })
            .collect();
        let body = if rows.is_empty() {
            crate::tracked(
                "thread-list-empty",
                EmptyState::new(
                    "thread-list-empty-state",
                    t("thread.list.empty"),
                    t("thread.list.emptyHint"),
                ),
            )
            .into_any_element()
        } else {
            div()
                .id("thread-list")
                .a11y_unnamed(Role::List)
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .flex()
                .flex_col()
                .children(rows)
                .into_any_element()
        };
        let close_focus = self.close_focus.clone();
        let parts = ListParts {
            icon: Some(IconName::MessagesSquare),
            title: t("layout.header.threads").into(),
            sub: ctx
                .state
                .channel(channel)
                .map(|c| format!("#{}", c.name).into()),
            close_id: "thread-list-close".into(),
            close_label: t("thread.close").into(),
            on_close: Rc::new(|_, window, cx| super::close_list(window, cx)),
            wrap_close: Some(Box::new(move |close| {
                tracked_focus("thread-list-close", &close_focus, close).into_any_element()
            })),
            close_focus: Some(self.close_focus.clone()),
            body,
        };
        div()
            .key_context("ThreadPane")
            .on_action(cx.listener(|_, _: &super::keys::ClosePane, window, cx| {
                super::close_list(window, cx);
            }))
            .h_full()
            .child(list_pane(parts))
            .child(crate::screens::messages::probe("thread-pane-box"))
            .into_any_element()
    }
}

/// The row's first line: the root's excerpt on one line cut with an ellipsis, or the note for a missing root in full (it
/// wraps).
fn excerpt_lines(
    excerpt: &str,
    missing: bool,
    height: f32,
    weight: gpui::FontWeight,
    pane_width: f32,
) -> Vec<dilla_desktop_ui::text::Line> {
    if missing {
        let width = pane_width - 2.0 * list_css::PAD_X - list_css::DOT - list_css::DOT_GAP;
        return dilla_desktop_ui::text::paragraph(excerpt, text::SM, height, color::FG_2, width);
    }
    vec![
        line(excerpt.to_owned(), text::SM, height, color::FG)
            .weight(weight)
            .ellipsis(),
    ]
}

/// One row: the unread dot's slot, the root's excerpt (bold when the thread has unread replies) and, under it, who wrote it
/// when this device holds the root in the timeline, the reply count and the last reply's time.
#[allow(clippy::too_many_arguments)]
fn list_row(
    i: usize,
    entry: &dilla_client::state::threads::ThreadListEntry,
    roots: &[MessageId],
    handle: &FocusHandle,
    handles: &std::collections::HashMap<MessageId, FocusHandle>,
    scroll: &ScrollHandle,
    ctx: &crate::slots::SlotCx,
    channel: dilla_client::state::ChannelId,
    pane_width: f32,
) -> gpui::AnyElement {
    let root = entry.root;
    let unread = ctx
        .state
        .threads
        .summary(channel, root)
        .map_or(0, |s| s.unread);
    let missing = entry.excerpt.is_empty();
    let excerpt = if missing {
        t("thread.rootMissing").to_owned()
    } else {
        let place = crate::screens::dms::names::place_of(&ctx.state, Some(channel));
        super::excerpt_line(&ctx.state, Some(channel), place, &entry.excerpt)
    };
    let author = ctx
        .state
        .timelines
        .get(&channel)
        .and_then(|t| t.items.iter().find(|m| m.msg_id == Some(root)))
        .filter(|m| m.state == TimelineItemState::Ok)
        .and_then(|m| m.sender_user)
        .map(|u| crate::screens::dms::names::name_in(&ctx.state, Some(channel), u));
    let count = if entry.count == 1 {
        t("thread.summary.one").to_owned()
    } else {
        tf(
            "thread.summary.other",
            &[("count", &entry.count.to_string())],
        )
    };
    let last = tf(
        "thread.summary.last",
        &[(
            "time",
            &time_of(u64::try_from(entry.last_ts).unwrap_or(0), ctx.clock),
        )],
    );
    let mut parts = Vec::new();
    parts.extend(author.clone());
    parts.push(count.clone());
    parts.push(last.clone());
    let meta = parts.join(" · ");
    // The row's accessible name (Ruling T9-d): the author once, as the row's lead, then the excerpt and the meta
    // without the author again.
    let mut said = vec![count, last];
    if unread > 0 {
        said.push(tf("activity.newCount", &[("n", &unread.to_string())]));
    }
    let said = said.join(", ");
    let label = match &author {
        Some(author) => tf(
            "thread.list.item",
            &[("author", author), ("excerpt", &excerpt), ("meta", &said)],
        ),
        None => tf(
            "thread.list.itemNoAuthor",
            &[("excerpt", &excerpt), ("meta", &said)],
        ),
    };
    let (text_h, meta_h) = (line_height(text::SM, 1.4), line_height(text::META, 1.4));
    let weight = if unread > 0 {
        font::WEIGHT_DISPLAY
    } else {
        font::WEIGHT_BODY
    };
    let order: Vec<(MessageId, FocusHandle)> = roots
        .iter()
        .filter_map(|r| handles.get(r).map(|h| (*r, h.clone())))
        .collect();
    let scroll = scroll.clone();
    let row = div()
        .id(SharedString::from(format!("thread-list-item-{i}")))
        .a11y(Role::Button, label)
        .track_focus(handle)
        .flex_none()
        .flex()
        .items_start()
        .gap(px(list_css::DOT_GAP))
        .px(px(list_css::PAD_X))
        .py(px(list_css::PAD_Y))
        .border_b_1()
        .border_color(color::HAIRLINE)
        .cursor_pointer()
        .hover(|s| s.bg(color::HOVER))
        .focus_visible(|s| s.shadow(crate::screens::timeline::inset_ring()))
        .on_click(move |_, window, cx| super::open_from_list(root, window, cx))
        .on_key_down(move |e: &gpui::KeyDownEvent, window, cx| {
            let key = e.keystroke.key.as_str();
            if matches!(key, "enter" | "space") {
                cx.stop_propagation();
                super::open_from_list(root, window, cx);
                return;
            }
            let Some(from) = order.iter().position(|(r, _)| *r == root) else {
                return;
            };
            let Some(to) = crate::screens::timeline::arrow_target(key, from, order.len()) else {
                return;
            };
            cx.stop_propagation();
            scroll.scroll_to_item(to);
            window.focus(&order[to].1, cx);
        })
        .child(
            // The unread dot's slot is always there, so the text lines up with and without it.
            div()
                .flex_none()
                .w(px(list_css::DOT))
                .h(px(text_h))
                .flex()
                .items_center()
                .when(unread > 0, |slot| {
                    slot.child(
                        div()
                            .size(px(list_css::DOT))
                            .rounded_full()
                            .bg(color::ACCENT),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(list_css::LINE_GAP))
                .children(excerpt_lines(&excerpt, missing, text_h, weight, pane_width))
                .child(line(meta, text::META, meta_h, color::FG_3).ellipsis()),
        );
    tracked_focus(row_id(i), handle, row).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::ChannelId;

    #[test]
    fn a_sent_reply_clears_the_draft() {
        assert_eq!(after_send(true, ""), AfterSend::ClearDraft);
        assert_eq!(after_send(true, "x"), AfterSend::ClearDraft);
    }

    #[test]
    fn a_failed_send_puts_the_typed_text_back() {
        assert_eq!(after_send(false, ""), AfterSend::Restore);
    }

    #[test]
    fn a_failed_send_keeps_what_was_typed_since() {
        assert_eq!(after_send(false, "new"), AfterSend::Keep);
    }

    fn data(has_earlier: bool) -> ThreadData {
        ThreadData {
            channel: ChannelId([0; 16]),
            root: None,
            replies: Vec::new(),
            has_earlier,
            count: 0,
        }
    }

    /// A reply naming a channel the reader sees: its row text names it and its link targets it.
    #[test]
    fn a_thread_rows_channel_link_names_and_targets_the_channel() {
        use dilla_client::state::{Channel, Community, CommunityId, UserId};
        let community = CommunityId([7; 16]);
        let id = ChannelId([6; 16]);
        let mut state = AppState::default();
        state.account.user_id = Some(UserId([9; 16]));
        state.communities.push(Community {
            id: community,
            name: "Midgard".into(),
            owner: UserId([9; 16]),
            policy_version: 0,
        });
        state.channels.push(Channel {
            id,
            community_id: community,
            kind: 0,
            mode: 0,
            name: "random".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        });
        let ctx = crate::slots::SlotCx {
            state: std::sync::Arc::new(state),
            community: Some(community),
            channel: Some(id),
            ..crate::slots::SlotCx::default()
        };
        let item = post(1, false, 2, &format!("go to <#{}>", id.hex()));
        let (_, text, links) = row_text_links(&item, &ctx, None);
        assert_eq!(text, "go to #random");
        assert_eq!(links.len(), 1);
        assert_eq!(
            links[0].target,
            crate::screens::messages::mentions::PillTarget::Channel(id)
        );
        assert_eq!(links[0].name, "random");
        assert_eq!(links[0].chars, 6..13);
        let (_, plain) = row_text(&item, &ctx, None);
        assert_eq!(plain, text);
    }

    /// A deleted row says so, that a moderator removed it, or that this device could not check who did.
    #[test]
    fn a_deleted_row_says_who_removed_it() {
        let ctx = crate::slots::SlotCx::default();
        let mut gone = post(1, false, 2, "");
        gone.state = TimelineItemState::Deleted;
        for (reason, key) in [
            ("", "shell.message.deleted"),
            (
                dilla_client::state::messages::REMOVAL_UNVERIFIED,
                "shell.message.deletedUnverified",
            ),
            (
                dilla_client::state::messages::REMOVED_BY_MODERATOR,
                "shell.message.deletedByModerator",
            ),
        ] {
            gone.reason = reason.into();
            let row = row_text(&gone, &ctx, None);
            assert_eq!(row, (ThreadRowKind::Note, t(key).to_owned()));
        }
    }

    /// A channel the reader may not see is `#unknown`, with no link and no part of its id.
    #[test]
    fn a_hidden_channel_in_a_thread_row_has_no_link() {
        let ctx = crate::slots::SlotCx::default();
        let hidden = ChannelId([0xab; 16]);
        let item = post(1, false, 2, &format!("go to <#{}>", hidden.hex()));
        let (_, text, links) = row_text_links(&item, &ctx, None);
        assert_eq!(text, "go to #unknown");
        assert!(links.is_empty());
        assert!(!text.contains("abab"));
    }

    /// A closed thread's row takes the focus; a row that is gone falls back to the first, and a list with none to the close
    /// button; a list opened before its read answered keeps asking until rows (or an empty answer) arrive.
    #[test]
    fn the_list_places_its_focus() {
        let (a, b, gone) = (MessageId([1; 16]), MessageId([2; 16]), MessageId([3; 16]));
        let rows = [a, b];
        assert_eq!(focus_place(None, false, &rows, true), Place::Nothing);
        assert_eq!(focus_place(Some(b), false, &rows, true), Place::Row(b));
        assert_eq!(focus_place(None, true, &rows, true), Place::Row(a));
        assert_eq!(
            focus_place(Some(gone), false, &rows, true),
            Place::Row(a),
            "a gone row"
        );
        assert_eq!(focus_place(Some(gone), false, &[], true), Place::Close);
        assert_eq!(
            focus_place(None, true, &[], true),
            Place::Close,
            "answered empty"
        );
        assert_eq!(
            focus_place(None, true, &[], false),
            Place::Wait,
            "not answered yet"
        );
        assert_eq!(focus_place(Some(a), true, &[], false), Place::Wait);
    }

    /// The button follows `has_earlier` and is disabled while a page is being read.
    #[test]
    fn the_earlier_button_follows_has_earlier() {
        assert_eq!(earlier_shown(None, false), None);
        assert_eq!(earlier_shown(Some(&data(false)), false), None);
        assert_eq!(earlier_shown(Some(&data(true)), false), Some(true));
        assert_eq!(earlier_shown(Some(&data(true)), true), Some(false));
    }

    /// The window's composers (the channel's and a thread's) both draw the list slot: only the one that reported the draft
    /// draws the list.
    #[gpui::test]
    fn the_list_belongs_to_the_composer_that_reported_the_draft(cx: &mut gpui::TestAppContext) {
        use crate::screens::commands;
        use crate::slots::SlotCx;
        cx.update(crate::install);
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let w = window.window_handle().window_id();
            let (channel_focus, thread_focus) = (cx.focus_handle(), cx.focus_handle());
            let ctx = SlotCx::default();
            commands::set_composer(w, &thread_focus, cx);
            commands::draft_changed(w, "/", cx);
            assert!(commands::picker(&ctx, &channel_focus, window, cx).is_none());
            assert!(commands::picker(&ctx, &thread_focus, window, cx).is_some());
            // The chips follow the same owner.
            assert!(crate::slots::composer_chips(&ctx, &channel_focus, window, cx).is_none());
        });
    }

    /// The picker's chips belong to the composer that reported the draft. The other composer sends its own text, never reads
    /// or clears the owner's chips or draft, and the owner's send still runs them. Both directions: the thread owns them,
    /// then the channel's composer does.
    #[gpui::test]
    fn a_composer_never_sends_or_clears_the_other_composers_chips(cx: &mut gpui::TestAppContext) {
        use crate::screens::commands::{self, SendDecision, chips};
        cx.update(crate::install);
        let ctx = crate::slots::SlotCx {
            channel: Some(ChannelId([3; 16])),
            ..crate::slots::SlotCx::default()
        };
        let root = MessageId([7; 16]);
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let w = window.window_handle().window_id();
            let (channel, thread) = (cx.focus_handle(), cx.focus_handle());
            let picked = |cx: &mut gpui::App| {
                let mut c = chips::Chips::new("shrug".into());
                c.values = vec!["hi".into()];
                let s = commands::picker_state_mut(w, cx);
                s.draft = "/shrug".into();
                s.chips = Some(c);
            };
            let send = |ctx: &crate::slots::SlotCx,
                        thread: Option<MessageId>,
                        from: &gpui::FocusHandle,
                        draft: &str,
                        cx: &mut gpui::App| {
                commands::on_send_in(ctx, thread, Some(from), draft, &|t| t.to_owned(), w, cx)
            };
            for (owner, other, other_thread) in
                [(&thread, &channel, None), (&channel, &thread, Some(root))]
            {
                commands::set_composer(w, owner, cx);
                picked(cx);
                assert_eq!(chips::draft(&ctx, other, w, cx), None, "not the other's");
                assert!(!chips::hold_unnamed_member(&ctx, other, w, cx));
                assert_eq!(
                    send(&ctx, other_thread, other, "own text", cx),
                    SendDecision::Post("own text".into())
                );
                assert_eq!(
                    chips::draft(&ctx, owner, w, cx).as_deref(),
                    Some("/shrug text:\"hi\""),
                    "the owner's chips stay"
                );
                assert_eq!(
                    commands::picker_state(w, cx).draft,
                    "/shrug",
                    "and its draft"
                );
                // The owner's own send runs its chips and clears them.
                let owner_thread = if owner == &thread { Some(root) } else { None };
                assert!(matches!(
                    send(&ctx, owner_thread, owner, "/shrug text:\"hi\"", cx),
                    SendDecision::Post(t) if t.ends_with(" hi") && t.contains('¯')
                ));
                assert!(commands::picker_state(w, cx).chips.is_none());
            }
        });
    }

    /// Each composer has its own picker (CommandPicker.tsx:153-169): a command picked in the thread, with its chip values,
    /// survives typing in the channel's composer, and the channel's draft survives going back.
    #[gpui::test]
    fn typing_in_one_composer_keeps_the_other_composers_picked_command(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::screens::commands::{self, chips};
        cx.update(crate::install);
        let ctx = crate::slots::SlotCx {
            channel: Some(ChannelId([3; 16])),
            ..crate::slots::SlotCx::default()
        };
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let w = window.window_handle().window_id();
            let (channel, thread) = (cx.focus_handle(), cx.focus_handle());
            commands::set_composer(w, &thread, cx);
            let mut picked = chips::Chips::new("shrug".into());
            picked.values = vec!["hi".into()];
            let s = commands::picker_state_mut(w, cx);
            s.draft = "/shrug".into();
            s.chips = Some(picked);
            // The channel composer types: its own state, its own draft.
            commands::set_composer(w, &channel, cx);
            commands::draft_changed(w, "hello", cx);
            assert!(commands::picker_state(w, cx).chips.is_none());
            assert_eq!(
                chips::draft(&ctx, &thread, w, cx).as_deref(),
                Some("/shrug text:\"hi\""),
                "the thread's picked command and its chip values survive"
            );
            assert!(commands::activate(w, &channel, false, cx));
            assert_eq!(commands::picker_state(w, cx).draft, "hello");
        });
    }

    /// Both composers show a list at once: a click or hover on one's row acts on that composer's own state, whichever drew
    /// last (so whichever is active between frames).
    #[gpui::test]
    fn a_click_on_a_list_picks_in_the_composer_it_belongs_to(cx: &mut gpui::TestAppContext) {
        use crate::screens::commands;
        cx.update(crate::install);
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let w = window.window_handle().window_id();
            let (channel, thread) = (cx.focus_handle(), cx.focus_handle());
            for (focus, rows) in [(&thread, ["help", "me"]), (&channel, ["shrug", "code"])] {
                commands::set_composer(w, focus, cx);
                let s = commands::picker_state_mut(w, cx);
                s.draft = "/".into();
                s.rows = Some(rows.map(str::to_owned).to_vec());
            }
            // The channel's state is the active one (it drew last); the click is on the thread's list.
            commands::pick_in(w, &thread, 1, cx);
            assert_eq!(
                commands::picker_state(w, cx).chips.map(|c| c.command),
                Some("me".into()),
                "the thread's row 1"
            );
            assert!(commands::highlight_in(w, &channel, 1, cx));
            assert_eq!(commands::picker_state(w, cx).selected, 1);
            commands::pick_in(w, &channel, 0, cx);
            assert_eq!(
                commands::picker_state(w, cx).chips.map(|c| c.command),
                Some("shrug".into()),
                "the channel's row 0"
            );
            assert!(commands::activate(w, &thread, false, cx));
            assert_eq!(
                commands::picker_state(w, cx).chips.map(|c| c.command),
                Some("me".into()),
                "the thread's pick is still its own"
            );
        });
    }

    /// The pane starts a thread's composer with an empty picker (the web's `key={rootMsgId}`): what was picked for thread
    /// A is not there to run in thread B.
    #[gpui::test]
    fn another_thread_starts_with_an_empty_picker(cx: &mut gpui::TestAppContext) {
        use crate::screens::commands::{self, chips};
        cx.update(crate::install);
        let channel = ChannelId([3; 16]);
        let (a, b) = (MessageId([7; 16]), MessageId([8; 16]));
        let ctx = crate::slots::SlotCx {
            channel: Some(channel),
            ..crate::slots::SlotCx::default()
        };
        let (_host, vcx) = cx.add_window_view(|_, _| Host(ctx.clone()));
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        let w = vcx.update(|window, cx| {
            super::super::open_thread(channel, a, &ctx, cx);
            window.window_handle().window_id()
        });
        draw(vcx);
        let field = vcx.update(|_, cx| {
            let pane = super::super::ui(cx)
                .windows
                .get(&w)
                .and_then(|p| p.pane.clone())
                .expect("the pane is drawn");
            let input = pane.read(cx).input();
            input.read(cx).focus_handle(cx)
        });
        vcx.update(|_, cx| {
            commands::set_composer(w, &field, cx);
            let mut picked = chips::Chips::new("shrug".into());
            picked.values = vec!["hi".into()];
            commands::picker_state_mut(w, cx).chips = Some(picked);
            assert!(chips::draft(&ctx, &field, w, cx).is_some(), "picked in A");
        });
        vcx.update(|_, cx| super::super::open_thread(channel, b, &ctx, cx));
        draw(vcx);
        vcx.update(|_, cx| {
            assert_eq!(chips::draft(&ctx, &field, w, cx), None, "nothing of A in B");
        });
    }

    /// A Bot's poll post in a thread reads as in the log (MessageItem.tsx `displayBody`): who asked while the poll is held,
    /// nothing while it is being verified, its own text once given up; a plain reply is untouched. The poll is held under
    /// its message's id with the thread it was posted in, so a poll of the log never shares its record.
    #[test]
    fn a_poll_in_a_thread_reads_who_asked() {
        use dilla_client::state::bot::{PollCheck, PollView};
        use dilla_client::state::{CommunityId, Member, UserId};
        let (community, channel) = (CommunityId([7; 16]), ChannelId([8; 16]));
        let (root, reply, plain) = (MessageId([3; 16]), MessageId([4; 16]), MessageId([5; 16]));
        let member = |user: u8, name: &str, kind: u8| Member {
            user_id: UserId([user; 16]),
            username: name.to_lowercase(),
            display: name.to_owned(),
            kind,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        let mut state = dilla_client::state::AppState::default();
        state.members.insert(
            community,
            vec![
                member(1, "Ada", 0),
                member(2, "bob", 0),
                member(9, "Glenn", 1),
            ],
        );
        state.account.user_id = Some(UserId([1; 16]));
        let item = |msg: MessageId, bot: bool, body: String| TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: format!("k{}", msg.0[0]),
            state: TimelineItemState::Ok,
            reason: String::new(),
            sender_user: Some(UserId([if bot { 9 } else { 1 }; 16])),
            sender_device: Some(dilla_client::state::DeviceId([9; 16])),
            own: false,
            bot,
            ts: 5,
            body,
            msg_id: Some(msg),
            seq: Some(5),
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        };
        let marker = format!("[dilla-poll:v1:{}]", "ab".repeat(16));
        let poll_post = item(
            reply,
            true,
            format!("Raid?\nBridge\nCloses: <t:1800003600:R>\n{marker}"),
        );
        let ctx = |state: &dilla_client::state::AppState| crate::slots::SlotCx {
            state: std::sync::Arc::new(state.clone()),
            community: Some(community),
            channel: Some(channel),
            clock: crate::screens::threads::Clock::Fixed { now: 0, utc: true },
            ..crate::slots::SlotCx::default()
        };
        let held = |thread| PollView {
            id: [0xab; 16],
            channel,
            thread,
            creator: UserId([2; 16]),
            question: "Raid?".into(),
            answers: vec!["Bridge".into()],
            multi: false,
            created_at: 0,
            due_at: 0,
            closed: false,
            counts: vec![0],
            my_choices: None,
            revision: 1,
            previews: vec![Vec::new()],
            distinct: 0,
            capped: false,
        };
        let at = Some(root);
        // Bodies are decrypted text: a mismatch prints lengths only.
        let same =
            |a: &str, b: &str| assert!(a == b, "{} bytes against {} bytes", a.len(), b.len());
        // Nothing held and a client running: the card's loading line stands for the text.
        same(&thread_body(&poll_post, &ctx(&state), true, at), "");
        // A thread's poll and the log's, held side by side under their own message ids.
        let log_post = item(root, true, format!("Other?\n{marker}"));
        state.bot.polls.insert(reply, held(Some(root)));
        state.bot.polls.insert(root, held(None));
        same(
            &thread_body(&poll_post, &ctx(&state), true, at),
            "bob asked:",
        );
        same(
            &thread_body(&log_post, &ctx(&state), true, None),
            "bob asked:",
        );
        // Each record is read only for its own place: the log's poll shown as the thread's root (the web passes the root's
        // id for the root row too) reads on its own check, here given up, and the thread's poll is none in the log.
        state
            .bot
            .root_poll_checks
            .insert(root, PollCheck::GaveUp(channel));
        let in_pane = thread_body(&log_post, &ctx(&state), true, at);
        assert!(
            in_pane.contains("Other?") && !in_pane.contains("[dilla-poll"),
            "{} bytes",
            in_pane.len()
        );
        let in_log = thread_body(&poll_post, &ctx(&state), true, None);
        assert!(in_log.contains("Raid?"), "{} bytes", in_log.len());
        // Dropping the thread's record leaves the log's one drawing as before.
        state.bot.polls.remove(&reply);
        same(
            &thread_body(&log_post, &ctx(&state), true, None),
            "bob asked:",
        );
        same(&thread_body(&poll_post, &ctx(&state), true, at), "");
        // A read that was given up shows the post's own text, local time and no marker.
        state
            .bot
            .poll_checks
            .insert(reply, PollCheck::GaveUp(channel));
        let text = thread_body(&poll_post, &ctx(&state), true, at);
        assert!(
            text.contains("Closes: Fri 15 Jan, 09:00 UTC"),
            "{} bytes",
            text.len()
        );
        assert!(!text.contains("[dilla-poll"), "{} bytes", text.len());
        // A plain reply is its body.
        let plain_post = item(plain, false, "hello".into());
        same(&thread_body(&plain_post, &ctx(&state), true, at), "hello");
        // A forged marker (a person's reply, or one whose credential claims Bot while the member is not) reads as its raw text,
        // with no "asked" line even where a record is held for its id; the card's gate is `a_forged_poll_marker_draws_no_card`.
        let mut forged = item(MessageId([6; 16]), false, format!("Raid?\n{marker}"));
        let mut claimed = forged.clone();
        claimed.bot = true;
        forged.msg_id = Some(MessageId([6; 16]));
        claimed.msg_id = Some(MessageId([7; 16]));
        state.bot.polls.insert(MessageId([6; 16]), held(Some(root)));
        state.bot.polls.insert(MessageId([7; 16]), held(Some(root)));
        for post in [&forged, &claimed] {
            let body = thread_body(post, &ctx(&state), true, at);
            same(&body, &post.body);
        }
    }

    /// A message of the open thread as a `TimelineItem`: `bot` is the credential's claim.
    fn post(sender: u8, bot: bool, msg: u8, body: &str) -> TimelineItem {
        use dilla_client::state::UserId;
        TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: format!("k{msg}"),
            state: TimelineItemState::Ok,
            reason: String::new(),
            sender_user: Some(UserId([sender; 16])),
            sender_device: None,
            own: false,
            bot,
            ts: 1,
            body: body.into(),
            msg_id: Some(MessageId([msg; 16])),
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

    fn member_of(user: u8, kind: u8) -> dilla_client::state::Member {
        dilla_client::state::Member {
            user_id: dilla_client::state::UserId([user; 16]),
            username: format!("u{user}"),
            display: String::new(),
            kind,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        }
    }

    /// A mention in a thread's root or reply, or in a pending or failed send, reads as `@name`, never as its token.
    #[test]
    fn a_mention_in_a_thread_row_reads_as_a_name() {
        use dilla_client::state::{CommunityId, UserId};
        let (community, channel) = (CommunityId([7; 16]), ChannelId([8; 16]));
        let mut state = dilla_client::state::AppState::default();
        let mut thim = member_of(5, 0);
        thim.username = "thim".into();
        state.members.insert(community, vec![thim]);
        let ctx = view_of(
            community,
            channel,
            crate::slots::SlotCx {
                state: std::sync::Arc::new(state),
                ..crate::slots::SlotCx::default()
            },
        );
        let body = format!("Hej <@{}>", UserId([5; 16]).hex());
        for (n, state_of) in [
            TimelineItemState::Ok,
            TimelineItemState::Pending,
            TimelineItemState::Failed,
        ]
        .into_iter()
        .enumerate()
        {
            let mut item = post(9, false, n as u8 + 1, &body);
            item.state = state_of;
            let (_, text) = row_text(&item, &ctx, Some(MessageId([1; 16])));
            assert_eq!(text, "Hej @thim");
            assert!(!text.contains("<@"));
        }
    }

    /// A row's body is the message's text with only its tokens named, as the log's body is: a joined emoji (ZWJ), a
    /// ZWNJ and a ZWSP stay as written, while a bidi control in a member's name is left out of the name put in.
    #[test]
    fn a_thread_row_keeps_its_bodys_own_characters() {
        use dilla_client::state::{CommunityId, UserId};
        let (community, channel) = (CommunityId([7; 16]), ChannelId([8; 16]));
        let mut state = dilla_client::state::AppState::default();
        let mut thim = member_of(5, 0);
        thim.username = "thim".into();
        thim.display = "\u{202e}Thim".into();
        state.members.insert(community, vec![thim]);
        let ctx = view_of(
            community,
            channel,
            crate::slots::SlotCx {
                state: std::sync::Arc::new(state),
                ..crate::slots::SlotCx::default()
            },
        );
        let own = "shipped 👩\u{200d}💻 on time, \u{645}\u{200c}\u{6cc} a\u{200b}b";
        let body = format!("<@{}> {own}", UserId([5; 16]).hex());
        for (n, state_of) in [
            TimelineItemState::Ok,
            TimelineItemState::Pending,
            TimelineItemState::Failed,
        ]
        .into_iter()
        .enumerate()
        {
            let mut item = post(9, false, n as u8 + 1, &body);
            item.state = state_of;
            let (_, text) = row_text(&item, &ctx, Some(MessageId([1; 16])));
            assert_eq!(text, format!("@Thim {own}"));
        }
    }

    /// The root row of a poll post, with nothing held: while the pane's own read runs the body is blank (its loading card
    /// stands for it), once that gave up (or a hint asks it again) it is the post's text, and the log's own checks of the same
    /// post (given up there) decide nothing here. Reverting the root's own checks makes the log's GaveUp blank-or-text
    /// decide, which fails the Pending and the log-independent cases.
    #[test]
    fn a_thread_roots_body_follows_its_own_checks() {
        use dilla_client::state::bot::PollCheck;
        use dilla_client::state::{CommunityId, UserId};
        let (community, channel) = (CommunityId([7; 16]), ChannelId([8; 16]));
        let root = MessageId([3; 16]);
        let marker = format!("[dilla-poll:v1:{}]", "ab".repeat(16));
        let post = post(9, true, 3, &format!("Raid?\n{marker}"));
        let mut state = dilla_client::state::AppState::default();
        state
            .members
            .insert(community, vec![member_of(1, 0), member_of(9, 1)]);
        state.account.user_id = Some(UserId([1; 16]));
        let ctx = |state: &dilla_client::state::AppState| crate::slots::SlotCx {
            state: std::sync::Arc::new(state.clone()),
            community: Some(community),
            channel: Some(channel),
            clock: crate::screens::threads::Clock::Fixed { now: 0, utc: true },
            ..crate::slots::SlotCx::default()
        };
        let text = |state: &dilla_client::state::AppState, thread| {
            thread_body(&post, &ctx(state), true, thread)
        };
        let is_text = |b: &str| b.contains("Raid?") && !b.contains("[dilla-poll");
        // Nothing read yet: blank, as the log's loading post (the card then starts its read).
        assert!(text(&state, Some(root)).is_empty(), "blank while loading");
        state.bot.root_poll_checks.insert(root, PollCheck::Pending);
        assert!(text(&state, Some(root)).is_empty(), "blank while read");
        // Given up (or asked again after a hint, which stays given up until it succeeds): the post's text.
        for gave_up in [PollCheck::GaveUp(channel), PollCheck::Retry(channel)] {
            state.bot.root_poll_checks.insert(root, gave_up);
            let body = text(&state, Some(root));
            assert!(is_text(&body), "the fallback text, {} bytes", body.len());
        }
        // The log's check of the same post is its own: given up there, the pane's root still reads.
        state.bot.root_poll_checks.clear();
        state
            .bot
            .poll_checks
            .insert(root, PollCheck::GaveUp(channel));
        assert!(
            text(&state, Some(root)).is_empty(),
            "the log's check is not the pane's"
        );
        let in_log = text(&state, None);
        assert!(
            is_text(&in_log),
            "the log's own fallback, {} bytes",
            in_log.len()
        );
    }

    /// The row of the thread pane draws the Bot's tag for a Bot's post only when the credential's claim and the member row
    /// agree: a full pane is drawn with one reply, so reverting `row`'s call of the tag's decision fails this.
    #[gpui::test]
    fn the_panes_row_draws_the_bot_tag_only_for_a_real_bot(cx: &mut gpui::TestAppContext) {
        use dilla_client::state::CommunityId;
        cx.update(crate::install);
        let (community, channel) = (CommunityId([7; 16]), ChannelId([8; 16]));
        let root = MessageId([3; 16]);
        let pane_of = |sender: u8, claim: bool| {
            let mut state = dilla_client::state::AppState::default();
            state.members.insert(
                community,
                vec![member_of(1, 0), member_of(2, 0), member_of(9, 1)],
            );
            state.threads.threads.insert(
                root,
                ThreadData {
                    channel,
                    root: Some(post(1, false, 3, "root")),
                    replies: vec![post(sender, claim, 4, "reply")],
                    has_earlier: false,
                    count: 1,
                },
            );
            view_of(
                community,
                channel,
                crate::slots::SlotCx {
                    state: std::sync::Arc::new(state),
                    ..crate::slots::SlotCx::default()
                },
            )
        };
        let (host, vcx) = cx.add_window_view(|_, _| Host(pane_of(9, true)));
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        vcx.update(|_, cx| super::super::open_thread(channel, root, &pane_of(9, true), cx));
        draw(vcx);
        assert!(
            vcx.debug_bounds("thread-bot-tag").is_some(),
            "claim and member row"
        );
        for (sender, claim, why) in [
            (2, true, "the claim alone"),
            (9, false, "the member row alone"),
        ] {
            vcx.update(|_, cx| host.update(cx, |host, _| host.0 = pane_of(sender, claim)));
            draw(vcx);
            assert!(vcx.debug_bounds("thread-bot-tag").is_none(), "{why}");
        }
    }

    /// The Bot's tag and tone need the credential's claim and a Bot member row both: a claim alone (a member who set the bit in
    /// its own credential) is a person (MessageItem `item.bot && isCommunityBot`).
    #[test]
    fn a_self_signed_bot_claim_is_no_bot_in_a_thread() {
        use dilla_client::state::{Member, UserId};
        let member = |user: u8, kind: u8| Member {
            user_id: UserId([user; 16]),
            username: "x".into(),
            display: String::new(),
            kind,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        let members = [member(1, 0), member(9, 1)];
        let post = |sender: u8, bot: bool| TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: "k".into(),
            state: TimelineItemState::Ok,
            reason: String::new(),
            sender_user: Some(UserId([sender; 16])),
            sender_device: None,
            own: false,
            bot,
            ts: 1,
            body: "hi".into(),
            msg_id: None,
            seq: None,
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        };
        let community = dilla_client::state::CommunityId([7; 16]);
        let mut state = dilla_client::state::AppState::default();
        state.members.insert(community, members.to_vec());
        let ctx = crate::slots::SlotCx {
            state: std::sync::Arc::new(state),
            community: Some(community),
            ..crate::slots::SlotCx::default()
        };
        // `row` draws the tag and the tone from this.
        assert!(is_bot_row(&ctx, &post(9, true)), "claim and member row");
        assert!(!is_bot_row(&ctx, &post(1, true)), "the claim alone");
        assert!(!is_bot_row(&ctx, &post(9, false)), "the member row alone");
    }

    /// A view of `channel`, which the state lists in `community`.
    fn view_of(
        community: dilla_client::state::CommunityId,
        channel: ChannelId,
        shown: crate::slots::SlotCx,
    ) -> crate::slots::SlotCx {
        let mut state = (*shown.state).clone();
        state.channels.push(dilla_client::state::Channel {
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
            group: dilla_client::state::ChannelGroupState::Active,
            private: false,
        });
        crate::slots::SlotCx {
            state: std::sync::Arc::new(state),
            community: Some(community),
            channel: Some(channel),
            ..shown
        }
    }

    /// The web closes the thread when the conversation changes (Shell.tsx:391) and draws one only beside its own channel
    /// (Shell.tsx:1478): moving to another server's channel closes the pane and empties its composer's picker, so no
    /// command picked in the thread runs under the other server. A thread of a channel that is not shown is no pane.
    #[gpui::test]
    fn another_server_closes_the_thread_and_runs_none_of_its_commands(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::screens::commands::{self, chips};
        use dilla_client::state::CommunityId;
        cx.update(crate::install);
        let (x, y) = (ChannelId([3; 16]), ChannelId([4; 16]));
        let root = MessageId([7; 16]);
        let in_a = view_of(CommunityId([1; 16]), x, crate::slots::SlotCx::default());
        let in_b = view_of(CommunityId([2; 16]), y, in_a.clone());
        let (host, vcx) = cx.add_window_view(|_, _| Host(in_a.clone()));
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        let w = vcx.update(|window, cx| {
            super::super::open_thread(x, root, &in_a, cx);
            window.window_handle().window_id()
        });
        draw(vcx);
        let field = vcx.update(|_, cx| {
            let (field, shown) = super::super::composer_of(w, cx).expect("the pane is drawn");
            assert_eq!(shown, root);
            commands::set_composer(w, &field, cx);
            commands::picker_state_mut(w, cx).chips = Some(chips::Chips::new("shrug".into()));
            assert!(
                chips::draft(&in_a, &field, w, cx).is_some(),
                "picked in the thread"
            );
            field
        });
        vcx.update(|_, cx| host.update(cx, |host, _| host.0 = in_b.clone()));
        draw(vcx);
        vcx.update(|window, cx| {
            assert_eq!(
                super::super::ui(cx).local_open,
                None,
                "the thread is closed"
            );
            assert!(!super::super::is_open(&in_b, w, cx));
            assert!(super::super::pane(&crate::router::Route::Root, window, cx).is_none());
            assert_eq!(super::super::composer_of(w, cx), None, "no thread is shown");
            assert_eq!(
                chips::draft(&in_b, &field, w, cx),
                None,
                "nothing picked runs"
            );
        });
        // A thread still open in a channel that is not shown (another window of the client opened it) draws no pane.
        vcx.update(|_, cx| super::super::ui(cx).local_open = Some(OpenThread { channel: x, root }));
        draw(vcx);
        vcx.update(|window, cx| {
            assert!(!super::super::is_open(&in_b, w, cx));
            assert!(super::super::pane(&crate::router::Route::Root, window, cx).is_none());
            assert_eq!(
                super::super::ui(cx).local_open,
                Some(OpenThread { channel: x, root }),
                "not this window's to close"
            );
        });
        // Another channel of the same server closes it too.
        vcx.update(|_, cx| host.update(cx, |host, _| host.0 = in_a.clone()));
        draw(vcx);
        assert!(vcx.update(|_, cx| super::super::is_open(&in_a, w, cx)));
        let in_a_other = view_of(CommunityId([1; 16]), y, in_a.clone());
        vcx.update(|_, cx| host.update(cx, |host, _| host.0 = in_a_other));
        draw(vcx);
        assert_eq!(vcx.update(|_, cx| super::super::ui(cx).local_open), None);
    }

    /// A thread's commands carry the thread's own server, read from its channel, never only the view's.
    #[test]
    fn a_thread_command_runs_under_the_threads_community() {
        use dilla_client::state::CommunityId;
        let (a, b) = (CommunityId([1; 16]), CommunityId([2; 16]));
        let (x, y) = (ChannelId([3; 16]), ChannelId([4; 16]));
        let in_a = view_of(a, x, crate::slots::SlotCx::default());
        let in_b = view_of(b, y, in_a);
        let at = at_thread(
            &in_b,
            OpenThread {
                channel: x,
                root: MessageId([7; 16]),
            },
        );
        assert_eq!(at.channel, Some(x));
        assert_eq!(
            at.community,
            Some(a),
            "the thread's server, not the shown one"
        );
        let own = at_thread(
            &in_b,
            OpenThread {
                channel: y,
                root: MessageId([8; 16]),
            },
        );
        assert_eq!(own.community, Some(b));
    }

    /// The pane's window: it records what it draws as the shell does (`threads::sync`), then draws the pane.
    struct Host(crate::slots::SlotCx);

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            super::super::sync(&self.0, window, cx);
            div().child(
                super::super::pane(&crate::router::Route::Root, window, cx)
                    .unwrap_or_else(|| div().into_any_element()),
            )
        }
    }

    /// Task 30's command memory binds a reopened draft to the thread it was typed in: the thread's composer takes it, and
    /// the picker opens on it; a draft left for another thread stays untaken.
    #[gpui::test]
    fn an_uncertain_thread_command_reopens_in_the_thread(cx: &mut gpui::TestAppContext) {
        use crate::screens::commands;
        cx.update(crate::install);
        let channel = ChannelId([3; 16]);
        let (root, other) = (MessageId([7; 16]), MessageId([8; 16]));
        let ctx = crate::slots::SlotCx {
            channel: Some(channel),
            ..crate::slots::SlotCx::default()
        };
        let (_host, vcx) = cx.add_window_view(|_, _| Host(ctx.clone()));
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        let w = vcx.update(|window, cx| {
            super::super::open_thread(channel, root, &ctx, cx);
            window.window_handle().window_id()
        });
        draw(vcx);
        let field = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|_, cx| {
                let pane = super::super::ui(cx)
                    .windows
                    .get(&w)
                    .and_then(|p| p.pane.clone())
                    .expect("the pane is drawn");
                let input = pane.read(cx).input();
                input.read(cx).value().to_string()
            })
        };
        assert_eq!(field(vcx), "");
        let at = |thread| Conversation {
            channel,
            thread: Some(thread),
        };
        vcx.update(|_, cx| commands::reopen(w, None, at(other), "/pin message:y".into(), cx));
        draw(vcx);
        assert_eq!(field(vcx), "", "another thread's draft is not taken here");
        assert!(
            vcx.update(|_, cx| commands::picker_state(w, cx).reopen)
                .is_some(),
            "it waits for its own thread"
        );
        vcx.update(|_, cx| commands::reopen(w, None, at(root), "/pin message:x".into(), cx));
        draw(vcx);
        assert_eq!(field(vcx), "/pin message:x", "the thread's composer");
        assert_eq!(
            vcx.update(|_, cx| commands::picker_state(w, cx).draft),
            "/pin message:x",
            "the picker opens on it"
        );
        assert!(
            vcx.update(|_, cx| commands::picker_state(w, cx).reopen)
                .is_none(),
            "taken once"
        );
    }

    /// Review of A7, I-1: the people of a DM are not looked up in the server that was looked at before it.
    #[test]
    fn a_thread_in_a_dm_names_its_people() {
        use crate::screens::dms::names::tests::dm_from_another_server;
        let dm = dm_from_another_server();
        let open = OpenThread {
            channel: dm.channel.unwrap(),
            root: MessageId([1; 16]),
        };
        let ctx = at_thread(&dm, open);
        for (user, want) in [(2, "Mira"), (1, "Ada"), (5, "a deleted account")] {
            let row = TimelineItem {
                sender_user: Some(dilla_client::state::UserId([user; 16])),
                ..post(1, false, 2, "hi")
            };
            assert_eq!(author_of(&ctx, &row), want);
        }
    }
}
