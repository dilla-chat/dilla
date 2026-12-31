//! The messages area's dialogs: the delete confirmation and the pins list (packages/ui `PinsDialog`, web
//! `conversation/Pins.tsx` and the delete `Dialog` of `Conversation.tsx`). They are drawn over the whole window, so the
//! shell hosts them with the other overlays (`slots::overlays` calls [`overlays`]).

use std::rc::Rc;
use std::sync::Arc;

use dilla_client::state::messages::PinnedItem;
use dilla_client::state::{AppState, ChannelId, MessageId};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, Window, div,
};

use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::dialog::Dialog;
use dilla_desktop_ui::components::settings::states::{CouldNotLoad, Skeleton};
use dilla_desktop_ui::text::{columns, line, paragraph, text_advance, wrap};
use dilla_desktop_ui::tokens::{color, font, text};

use super::actions::{failure_code, report_failure};
use super::removal;
use super::ui::{self, handle};
use crate::format;
use crate::screens::messages::css::len;
use crate::slots::SlotCx;
use crate::strings::{t, tf};

/// The dialogs the state asks for, in paint order: the delete confirmation, the pins, the removal, the report. They
/// draw with what the timeline was last drawn with, but `state` is this frame's: they are drawn before the timeline, and
/// what is behind by a frame stays so until something else changes.
pub fn overlays(state: &Arc<AppState>, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let Some(ui) = handle(window, cx) else {
        return Vec::new();
    };
    let Some(drawn) = ui.read(cx).ctx.clone() else {
        return Vec::new();
    };
    let ctx = &SlotCx {
        state: state.clone(),
        ..drawn
    };
    let (deleting, pins, busy) = {
        let s = ui.read(cx);
        (s.deleting, s.pins, s.deleting_busy)
    };
    let mut out = Vec::new();
    if deleting.is_some() {
        let close = ui.clone();
        let button = Button::new("message-delete-confirm", t("shell.delete.confirm"))
            .variant(ButtonVariant::Danger)
            .size(ButtonSize::Dialog)
            .blocked(busy)
            .on_click(move |_, window, cx| confirm_delete(window, cx));
        let body = div().flex().flex_col().children(paragraph(
            t("shell.delete.body"),
            text::UI,
            dilla_desktop_ui::text::root_line_height(text::UI),
            color::FG_2,
            440.0,
        ));
        out.push(
            Dialog::new(
                "message-delete",
                t("shell.delete.title"),
                t("shell.delete.cancel"),
            )
            .body(body)
            // Tracked, so a pointer can find it (the tests' and the automation build's bounds).
            .footer(crate::tracked_box("message-delete-confirm", button))
            // Review I4: no Cancel, Escape or scrim while the delete is in flight (it would still delete after Cancel).
            .can_close(!busy)
            .on_close(move |_, cx| close.update(cx, |ui, cx| ui.cancel_delete(cx)))
            .into_any_element(),
        );
    }
    if let Some(channel) = pins {
        out.push(pins_dialog(ctx, channel, &ui, window, cx));
    }
    if let Some(dialog) = removal::dialog(&ui, window, cx) {
        out.push(dialog);
    }
    out.extend(super::report::dialog(&ui, window, cx));
    out
}

pub(crate) fn name_of(
    state: &AppState,
    channel: ChannelId,
    user: Option<dilla_client::state::UserId>,
) -> String {
    user.map_or_else(
        || t("shell.status.unknown").to_owned(),
        |user| crate::screens::dms::names::name_in(state, Some(channel), user),
    )
}

/// What the pins dialog shows for a channel: told apart so a read that has not landed (or failed) never reads as
/// "nothing is pinned".
#[derive(Debug, PartialEq, Eq)]
pub enum PinsView<'a> {
    /// The read has not landed (or is parked for a group that cannot be read yet).
    Loading,
    /// The read failed; Retry reads again.
    Failed,
    /// Read, and nothing is pinned.
    Empty,
    List(&'a [PinnedItem]),
}

/// `loaded` is the client's published pins (absent until the read lands: `close_pins` removes them), `failed` the UI's
/// record of a failed read. A failure wins over stale pins.
pub fn pins_view(loaded: Option<&Vec<PinnedItem>>, failed: bool) -> PinsView<'_> {
    match (failed, loaded) {
        (true, _) => PinsView::Failed,
        (false, None) => PinsView::Loading,
        (false, Some(pins)) if pins.is_empty() => PinsView::Empty,
        (false, Some(pins)) => PinsView::List(pins),
    }
}

/// The pins dialog's Retry: forgets the failure and reads the pins once more. A press while no failure is recorded
/// (a second press before the redraw, a closed dialog) reads nothing.
fn retry_pins(ui: &gpui::Entity<ui::MessageUi>, channel: ChannelId, cx: &mut App) {
    // No client to read with: the failure stays, so the dialog does not wait on a read that never comes.
    let Some(client) = ui.read(cx).ctx.as_ref().and_then(|c| c.client.clone()) else {
        return;
    };
    let mut read = None;
    ui.update(cx, |u, _| {
        u.retry_pins(channel, |token| {
            read = Some((token, client.messages().load_pins(channel)));
        });
    });
    if let Some((token, read)) = read {
        ui::watch_pins_read(ui.clone(), channel, token, read, cx);
    }
}

fn pins_dialog(
    ctx: &SlotCx,
    channel: ChannelId,
    ui: &gpui::Entity<ui::MessageUi>,
    _window: &mut Window,
    cx: &App,
) -> AnyElement {
    let state = &ctx.state;
    let name = state
        .channel(channel)
        .map_or_else(String::new, |c| c.name.clone());
    let failed = ui.read(cx).pins_error.contains(&channel);
    let view = pins_view(state.messages.pins.get(&channel), failed);
    let pins: &[PinnedItem] = match view {
        PinsView::List(pins) => pins,
        _ => &[],
    };
    let (can_unpin, note) = pins_gate_of(state, channel);
    let mut list = div().flex().flex_col().w_full();
    // PinsDialog.css `__note`: the meta size in --fg-3, 12px over the list.
    if let Some(note) = note {
        list = list.child(div().w_full().pb(len(12.)).children(paragraph(
            t(note),
            text::META,
            dilla_desktop_ui::text::root_line_height(text::META),
            color::FG_3,
            480.0 - 32.0,
        )));
    }
    if view == PinsView::Loading {
        list = list.child(Skeleton::new("pins-loading", 3, t("shell.pins.loading")));
    }
    if view == PinsView::Failed {
        let retry = ui.clone();
        list = list.child(CouldNotLoad::new(
            "pins-error",
            t("shell.pins.failed"),
            t("settingsRedesign.state.retry"),
            move |_w, cx| {
                retry_pins(&retry, channel, cx);
                cx.refresh_windows();
            },
        ));
    }
    if view == PinsView::Empty {
        list = list.child(
            div()
                .id("pins-empty")
                .role(Role::Status)
                .live(Live::Polite)
                .aria_label(t("shell.pins.empty"))
                .w_full()
                .py(len(12.))
                .flex()
                .justify_center()
                .child(line(
                    t("shell.pins.empty"),
                    text::UI,
                    dilla_desktop_ui::text::root_line_height(text::UI),
                    color::FG_3,
                )),
        );
    }
    for (n, pin) in pins.iter().enumerate() {
        // The buttons are their pin's, wherever it stands: with it goes the focus on them.
        let pin_id = |what| gpui::SharedString::from(format!("pins-{what}-{}", pin.msg_id.hex()));
        let author = name_of(state, channel, pin.sender_user);
        let by = tf(
            "shell.pins.by",
            &[("name", &name_of(state, channel, Some(pin.pinned_by)))],
        );
        let when = pin_time(pin.ts, ctx.clock);
        let lh = dilla_desktop_ui::text::root_line_height(text::SM);
        let excerpt_group = dilla_desktop_ui::text::next_group();
        let text_lines: Vec<_> =
            pin_excerpt_lines(state, channel, &pin.excerpt, text::SM, 480.0 - 32.0)
                .into_iter()
                .map(|l| line(l, text::SM, lh, color::FG_BODY).group(excerpt_group))
                .collect();
        // Pins.tsx: `canUnpin === false` hides the unpin buttons (the reader may not pin here).
        let unpin = can_unpin.then(|| {
            let msg = pin.msg_id;
            Button::new(pin_id("unpin"), t("shell.message.unpin"))
                .variant(ButtonVariant::Ghost)
                .on_click(move |_, window, cx| unpin_from_pins(channel, msg, window, cx))
        });
        let jump = {
            let msg = pin.msg_id;
            Button::new(pin_id("jump"), t("shell.pins.jump"))
                .variant(ButtonVariant::Default)
                .on_click(move |_, window, cx| jump_from_pins(channel, msg, window, cx))
        };
        let item = div()
            .flex()
            .flex_col()
            .gap(len(4.))
            .py(len(10.))
            .px(len(16.))
            .when_else_border(n);
        list = list.child(
            item.child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(len(8.))
                    .child(
                        line(
                            author,
                            text::SM,
                            dilla_desktop_ui::text::root_line_height(text::SM),
                            color::FG,
                        )
                        .weight(font::WEIGHT_DISPLAY),
                    )
                    .child(line(
                        when,
                        text::META,
                        dilla_desktop_ui::text::root_line_height(text::META),
                        color::FG_3,
                    )),
            )
            .child(div().flex().flex_col().children(text_lines))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(len(6.))
                    .child(div().flex_1().child(line(
                        by,
                        text::META,
                        dilla_desktop_ui::text::root_line_height(text::META),
                        color::FG_3,
                    )))
                    .child(jump)
                    .children(unpin),
            ),
        );
    }
    let close = ui.clone();
    Dialog::new(
        "message-pins",
        tf("shell.pins.title", &[("channel", &name)]),
        t("shell.pins.close"),
    )
    .body(list)
    .on_close(move |_, cx| close.update(cx, |ui, cx| ui.close_pins(cx)))
    .into_any_element()
}

/// The delete dialog's confirm: the message waiting for its confirmation is deleted for everyone. The dialog stays, its
/// confirm busy, until the answer; then it closes, after the command error toast when the delete was refused. A second
/// press while busy sends nothing.
pub fn confirm_delete(window: &mut Window, cx: &mut App) {
    let Some(ui) = handle(window, cx) else {
        return;
    };
    let (deleting, busy, client) = {
        let s = ui.read(cx);
        (
            s.deleting,
            s.deleting_busy,
            s.ctx.as_ref().and_then(|c| c.client.clone()),
        )
    };
    if busy {
        return;
    }
    let (Some(d), Some(client)) = (deleting, client) else {
        ui.update(cx, |ui, cx| ui.cancel_delete(cx));
        return;
    };
    // The delete opts in to the unsent deadline: a socket that cannot take it fails it `E_NETWORK` after 15 s.
    let done = dilla_client::waited(|| client.messages().delete(d.channel, d.msg));
    let id = window.window_handle().window_id();
    ui.update(cx, |ui, cx| {
        ui.deleting_busy = true;
        cx.notify();
    });
    cx.spawn(async move |cx| {
        let code = failure_code(&done.await);
        cx.update(|cx| {
            report_failure(id, code, cx);
            ui.update(cx, |ui, cx| {
                // Only this confirmation's dialog closes: another message may be asked about by now.
                if ui
                    .deleting
                    .is_some_and(|x| x.channel == d.channel && x.msg == d.msg)
                {
                    ui.cancel_delete(cx);
                }
            });
        });
    })
    .detach();
}

/// The pins dialog's Unpin on the pin of `msg` in `channel`: the list is read until the pin is gone from it
/// ([`ui::read_until_unpinned`]); the dialog stays. An unpin that could not be queued is the command error toast, and a
/// failed read the dialog's error.
pub fn unpin_from_pins(channel: ChannelId, msg: MessageId, window: &mut Window, cx: &mut App) {
    let Some(ui) = handle(window, cx) else {
        return;
    };
    // The reader may not pin here: nothing is offered, and nothing is sent.
    if ui
        .read(cx)
        .ctx
        .as_ref()
        .is_some_and(|c| !pins_gate_of(&c.state, channel).0)
    {
        return;
    }
    if let Some(client) = ui.read(cx).ctx.as_ref().and_then(|c| c.client.clone()) {
        let done = client.messages().pin(channel, msg, false);
        let id = window.window_handle().window_id();
        let client = Rc::downgrade(&client);
        let ui = ui.clone();
        cx.spawn(async move |cx| {
            let code = failure_code(&done.await);
            cx.update(|cx| {
                if code.is_some() {
                    report_failure(id, code, cx);
                    return;
                }
                let held = client.clone();
                let read = move || Some(client.upgrade()?.messages().load_pins(channel));
                let listed = move |msg: MessageId| {
                    held.upgrade().is_some_and(|client| {
                        let state = client.state().borrow().clone();
                        let pins = state.messages.pins.get(&channel);
                        pins.is_some_and(|pins| pins.iter().any(|p| p.msg_id == msg))
                    })
                };
                ui::read_until_unpinned(ui, channel, msg, read, listed, cx);
            });
        })
        .detach();
    }
    ui.update(cx, |_, cx| cx.notify());
}

/// The pins dialog's Jump on the pin of `msg` in `channel`: the dialog closes and the log scrolls to the message and
/// flashes it; the pin of a thread's reply (no row of the channel) opens that thread instead (Shell.tsx `threadOfJump`).
pub fn jump_from_pins(channel: ChannelId, msg: MessageId, window: &mut Window, cx: &mut App) {
    let Some(ui) = handle(window, cx) else {
        return;
    };
    let Some(ctx) = ui.read(cx).ctx.clone() else {
        return;
    };
    let root = ctx
        .state
        .messages
        .pins
        .get(&channel)
        .and_then(|pins| pins.iter().find(|p| p.msg_id == msg))
        .and_then(|p| p.thread_root);
    if let Some(root) = root {
        ui.update(cx, |ui, cx| ui.close_pins(cx));
        crate::screens::threads::open_thread(channel, root, &ctx, cx);
        return;
    }
    let key = ctx.state.timelines.get(&channel).and_then(|tl| {
        tl.items
            .iter()
            .find(|i| i.msg_id == Some(msg))
            .map(|i| i.key.clone())
    });
    ui.update(cx, |ui, cx| {
        ui.close_pins(cx);
        match key {
            Some(key) => ui.jump_to(key, cx),
            // Conversation.tsx: a message the log has not loaded is not jumped to; the conversation says so.
            None => ui.not_loaded(channel, cx),
        }
    });
}

/// How many lines of a pinned message the pins dialog shows.
pub const PIN_PREVIEW_LINES: usize = 3;

/// A pin's excerpt as the lines the dialog shows: its `<@id>` and `<#id>` tokens read as names (`excerpt_body`, the
/// body's own naming: a joined emoji keeps its joiner), a channel the reader cannot see as "#unknown".
fn pin_excerpt_lines(
    state: &AppState,
    channel: ChannelId,
    excerpt: &str,
    size: Pixels,
    width: f32,
) -> Vec<String> {
    pin_preview(
        &super::mentions::excerpt_body(state, Some(channel), None, excerpt),
        size,
        width,
    )
}

/// A pin's preview (Task 9): the message's own line breaks kept, wrapped to `width` px at `size` at its glyphs' widths
/// (`text::wrap`: an emoji or a CJK char takes its fallback glyph's width), at most [`PIN_PREVIEW_LINES`] lines; when
/// there is more, the last shown line ends in "…", whole grapheme clusters dropped before it until it fits `width`.
pub fn pin_preview(text: &str, size: Pixels, width: f32) -> Vec<String> {
    use unicode_segmentation::UnicodeSegmentation;
    let columns = columns(size, width).max(2);
    // A bounded read: a very long message needs no more than the lines it can show (no glyph is narrower than a mono
    // cell's quarter).
    let bounded: String = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .take(columns * PIN_PREVIEW_LINES * 4)
        .collect();
    let mut lines = wrap(bounded.trim_end_matches('\n'), size, width);
    let cut = text.chars().count() > bounded.chars().count();
    if lines.len() > PIN_PREVIEW_LINES || (cut && lines.len() == PIN_PREVIEW_LINES) {
        lines.truncate(PIN_PREVIEW_LINES);
        if let Some(last) = lines.last_mut() {
            let mut kept: Vec<&str> = last.trim_end().graphemes(true).collect();
            let fits = |kept: &[&str]| {
                text_advance(&format!("{}…", kept.concat()), f32::from(size)) <= width + 0.01
            };
            while !kept.is_empty() && !fits(&kept) {
                kept.pop();
            }
            *last = format!("{}…", kept.concat());
        }
    }
    lines
}

/// A pin's time in the dialog (Pins.tsx `formatRelative`), in the zone the log draws its rows in (the clock's: a fixture's
/// frozen clock is UTC whatever the OS zone), so a pin reads the same time as its message in the log.
pub fn pin_time(ts: u64, clock: crate::screens::shell::Clock) -> String {
    let zone = |secs: i64| clock.offset(secs.max(0));
    format::relative_in(ts, clock.now(), &zone, &format::date_locale())
}

/// The pins dialog's gate for a reader with the channel's permission `bits` (`None`: unknown, or a DM): whether Unpin is
/// offered and the note under the title (Conversation.tsx: `canUnpin`, `note`).
pub fn pins_gate(bits: Option<u64>) -> (bool, Option<&'static str>) {
    let pin = u64::from(dilla_client::features::roles::perm::PIN_MESSAGES);
    (
        bits.is_none_or(|b| b & pin != 0),
        bits.is_some().then_some("perm.pinsNote"),
    )
}

/// [`pins_gate`] for the reader of `channel` (the one resolver, `roles::viewer_channel_bits`).
fn pins_gate_of(state: &AppState, channel: ChannelId) -> (bool, Option<&'static str>) {
    pins_gate(dilla_client::features::roles::viewer_channel_bits(
        state, channel,
    ))
}

/// A pin row's top rule: every row but the first has a 1px hairline above it.
trait PinRow: Styled + Sized {
    fn when_else_border(self, n: usize) -> Self;
}

impl PinRow for gpui::Div {
    fn when_else_border(self, n: usize) -> Self {
        if n == 0 {
            self.pt(len(0.))
        } else {
            self.border_t_1().border_color(color::HAIRLINE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin() -> PinnedItem {
        PinnedItem {
            msg_id: MessageId([1; 16]),
            seq: 1,
            sender_user: None,
            excerpt: String::new(),
            pinned_by: dilla_client::state::UserId([2; 16]),
            pinned_seq: 1,
            ts: 0,
            thread_root: None,
        }
    }

    #[test]
    fn pins_view_tells_unread_from_empty() {
        assert_eq!(pins_view(None, false), PinsView::Loading);
        assert_eq!(pins_view(Some(&vec![]), false), PinsView::Empty);
        let one = vec![pin()];
        assert!(matches!(pins_view(Some(&one), false), PinsView::List(l) if l.len() == 1));
        assert_eq!(pins_view(None, true), PinsView::Failed);
        // A failed retry wins over stale pins.
        assert_eq!(pins_view(Some(&one), true), PinsView::Failed);
    }

    const PIN: u64 = dilla_client::features::roles::perm::PIN_MESSAGES as u64;
    /// The previews' font size in these tests: 10px, so a mono cell is 6px.
    const PREVIEW_PX: f32 = 10.0;

    /// Task 9: a pin's preview keeps the message's line breaks and shows at most three lines, the last ending in "…".
    #[test]
    fn a_pin_preview_keeps_line_breaks_up_to_three_lines() {
        // At 10px a mono cell is 6px: 20 columns in 120px, 10 in 60px.
        let at = |s: &str, cols: f32| pin_preview(s, gpui::px(PREVIEW_PX), cols * 6.0);
        assert_eq!(at("one\ntwo", 20.0), ["one", "two"]);
        assert_eq!(at("one\r\ntwo\r\n", 20.0), ["one", "two"]);
        assert_eq!(at("a\n\nb", 20.0), ["a", "", "b"], "a blank line stays");
        assert_eq!(at("one\ntwo\nthree\nfour", 20.0), ["one", "two", "three…"]);
        // A long line wraps, and the three lines of a longer text end in the ellipsis within the width.
        let long = at(&"word ".repeat(40), 10.0);
        assert_eq!(long.len(), 3);
        assert!(long[2].ends_with('…') && long[2].chars().count() <= 10);
        assert_eq!(at("short", 20.0), ["short"]);
    }

    /// R5: a pin's excerpt reads its channel tokens as names for a reader who may see the channel and as `#unknown`
    /// for one who may not, never the id.
    #[test]
    fn a_pin_preview_names_its_tokens() {
        use dilla_client::state::{Channel, ChannelGroupState, Community, CommunityId, UserId};
        let c = CommunityId([1; 16]);
        let (here, secret) = (ChannelId([2; 16]), ChannelId([3; 16]));
        let mut state = AppState::default();
        state.account.user_id = Some(UserId([9; 16]));
        state.communities.push(Community {
            id: c,
            name: "Midgard".into(),
            owner: UserId([8; 16]),
            policy_version: 0,
        });
        for (id, name) in [(here, "general"), (secret, "staff")] {
            state.channels.push(Channel {
                id,
                community_id: c,
                kind: 0,
                mode: 0,
                name: name.into(),
                topic: String::new(),
                parent_id: None,
                position: 0,
                slowmode: 0,
                text_group_id: None,
                group: ChannelGroupState::Active,
                private: false,
            });
        }
        let size = gpui::px(PREVIEW_PX);
        let body = format!("see <#{}> and <#{}>", here.hex(), secret.hex());
        // The reader's bits are not known: both channels read as unknown, and no id shows.
        let lines = pin_excerpt_lines(&state, here, &body, size, 1000.0);
        assert_eq!(lines, ["see #unknown and #unknown"]);
        // The reader owns the community: both channels show their names.
        state.communities[0].owner = UserId([9; 16]);
        let lines = pin_excerpt_lines(&state, here, &body, size, 1000.0);
        assert_eq!(lines, ["see #general and #staff"]);
    }

    /// A pin of a message with a spoiler across the excerpt's end shows none of the spoiler's text.
    #[test]
    fn a_cut_pin_excerpt_hides_the_spoilers_start() {
        use dilla_client::features::notify::{EXCERPT_CHARS, excerpt};
        let body = "x".repeat(110) + "||secret||";
        let excerpt = excerpt(&body, EXCERPT_CHARS);
        let state = AppState::default();
        let lines = pin_excerpt_lines(
            &state,
            ChannelId([2; 16]),
            &excerpt,
            gpui::px(PREVIEW_PX),
            2000.0,
        );
        let shown = lines.join("\n");
        assert!(!shown.contains("sec"), "{shown}");
        assert!(shown.ends_with("spoiler"));
        // Any other `||` is text.
        for short in ["run a || b", "`x || y`"] {
            let lines = pin_excerpt_lines(
                &state,
                ChannelId([2; 16]),
                short,
                gpui::px(PREVIEW_PX),
                2000.0,
            );
            assert_eq!(lines, [short]);
        }
    }

    /// A pin keeps a joined emoji's ZWJ (body naming), and a hidden channel there still reads `#unknown`.
    #[test]
    fn a_pin_keeps_its_joiner_and_hides_a_hidden_channel() {
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let state = AppState::default();
        let body = format!("{family} <#{}>", ChannelId([3; 16]).hex());
        let lines = pin_excerpt_lines(
            &state,
            ChannelId([2; 16]),
            &body,
            gpui::px(PREVIEW_PX),
            1000.0,
        );
        assert_eq!(lines, [format!("{family} #unknown")]);
        assert!(!lines[0].contains("0303"));
    }

    /// Review T1-c: a pin of CJK or emoji wraps at its glyphs' widths, so no line is wider than the card, and the "…" cut
    /// drops whole clusters (a ZWJ family is never split).
    #[test]
    fn a_wide_pin_preview_stays_inside_its_width_and_cuts_whole_clusters() {
        use unicode_segmentation::UnicodeSegmentation;
        let size = gpui::px(PREVIEW_PX);
        let wide = |l: &str| text_advance(l, 10.0);
        // Ten mono columns; with no shaper a CJK char is two cells (12px), so five a line.
        let cjk = pin_preview(&"\u{65E5}".repeat(30), size, 60.0);
        assert_eq!(cjk.len(), 3);
        assert!(cjk.iter().all(|l| wide(l) <= 60.01), "{cjk:?}");
        assert!(cjk[2].ends_with('…'));
        // Two families fit a line; the last line's "…" does not fit beside both, so one whole family is dropped.
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let fam = dilla_desktop_ui::text::char_advance(family, 10.0);
        let width = 2.0 * fam + 3.0;
        let lines = pin_preview(&family.repeat(8), size, width);
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|l| wide(l) <= width + 0.01), "{lines:?}");
        assert_eq!(lines[2], format!("{family}…"));
        for l in &lines {
            assert!(
                l.graphemes(true).all(|g| g == family || g == "…"),
                "{l:?} splits a family"
            );
        }
    }

    /// Task 28 item 11 (Conversation.tsx's jump effect): a jump to a message the log has not loaded (a pin of an older
    /// one) does not vanish: the conversation says the original is further back (`shell.message.replyNotLoaded`), until
    /// dismissed, in that conversation only.
    #[gpui::test]
    fn a_jump_to_a_message_not_loaded_says_so(cx: &mut gpui::TestAppContext) {
        let channel = ChannelId([4; 16]);
        let (_, vcx) = cx.add_window_view(|_, _| gpui::Empty);
        let ui = vcx.update(|window, cx| {
            let ui = super::super::ui::ui_for_test(window.window_handle().window_id(), cx);
            ui.update(cx, |u, _| {
                u.ctx = Some(SlotCx {
                    channel: Some(channel),
                    ..SlotCx::default()
                })
            });
            ui
        });
        vcx.update(|window, cx| jump_from_pins(channel, MessageId([9; 16]), window, cx));
        assert_eq!(
            ui.read_with(vcx, |u, _| u.notice_in(channel)),
            Some("shell.message.replyNotLoaded")
        );
        assert_eq!(
            ui.read_with(vcx, |u, _| u.notice_in(ChannelId([5; 16]))),
            None,
            "another conversation shows none"
        );
        ui.update(vcx, |u, cx| u.dismiss_notice(cx));
        assert_eq!(ui.read_with(vcx, |u, _| u.notice_in(channel)), None);
    }

    /// A window that draws the messages area's dialogs, as the shell's overlays do.
    struct Overlays;

    impl gpui::Render for Overlays {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let ctx = handle(window, cx).and_then(|ui| ui.read(cx).ctx.clone());
            let shown = ctx.map(|ctx| overlays(&ctx.state, window, cx));
            div().size_full().children(shown.unwrap_or_default())
        }
    }

    /// Review I4 (T1 x T5): while its delete is in flight the dialog cannot be closed (Escape, Cancel), so the message is
    /// never deleted after the person pressed Cancel, and asking about another message does not replace it (its answer
    /// would close the new dialog). Once the answer is in, Escape closes it again.
    #[gpui::test]
    fn the_delete_dialog_holds_while_its_request_is_in_flight(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let channel = ChannelId([4; 16]);
        let (first, second) = (MessageId([1; 16]), MessageId([2; 16]));
        let (_, vcx) = cx.add_window_view(|_, _| Overlays);
        let ui = vcx.update(|window, cx| {
            let ui = super::super::ui::ui_for_test(window.window_handle().window_id(), cx);
            ui.update(cx, |u, cx| {
                u.ctx = Some(SlotCx {
                    channel: Some(channel),
                    ..SlotCx::default()
                });
                u.ask_delete(channel, first, cx);
                u.deleting_busy = true;
            });
            ui
        });
        vcx.run_until_parked();
        let asked = |vcx: &mut gpui::VisualTestContext| {
            ui.read_with(vcx, |u, _| (u.deleting.map(|d| d.msg), u.deleting_busy))
        };
        vcx.simulate_keystrokes("escape");
        assert_eq!(
            asked(vcx),
            (Some(first), true),
            "Escape waits for the answer"
        );
        let cancel = vcx
            .debug_bounds("dialog-close-button")
            .expect("the dialog's Cancel is drawn");
        vcx.simulate_click(cancel.center(), gpui::Modifiers::none());
        assert_eq!(
            asked(vcx),
            (Some(first), true),
            "Cancel waits for the answer"
        );
        ui.update(vcx, |u, cx| u.ask_delete(channel, second, cx));
        assert_eq!(asked(vcx), (Some(first), true), "another ask waits too");
        // The answer is in (`confirm_delete` closes this dialog; here only the flag goes): Escape closes it.
        ui.update(vcx, |u, cx| {
            u.deleting_busy = false;
            cx.notify();
        });
        vcx.run_until_parked();
        vcx.simulate_keystrokes("escape");
        assert_eq!(asked(vcx), (None, false));
    }

    /// Review L I2 (Conversation.tsx's PinsPanel props): Unpin is offered with the channel's pin_messages bit or while
    /// the bits are unknown (`canUnpin`); the note shows once the bits are known (`perm.pinsNote`; absent in a DM).
    #[test]
    fn the_pins_dialog_gates_unpin_on_the_pin_messages_bit() {
        let read = 1;
        assert_eq!(pins_gate(Some(read)), (false, Some("perm.pinsNote")));
        assert_eq!(pins_gate(Some(read | PIN)), (true, Some("perm.pinsNote")));
        assert_eq!(pins_gate(None), (true, None));
    }

    /// Review of A7, I-1: the people of a DM are not looked up in the server that was looked at before it.
    #[test]
    fn a_pin_in_a_dm_names_its_people() {
        use crate::screens::dms::names::tests::dm_from_another_server;
        let ctx = dm_from_another_server();
        for (user, want) in [(2, "Mira"), (1, "Ada"), (5, "a deleted account")] {
            let user = Some(dilla_client::state::UserId([user; 16]));
            assert_eq!(name_of(&ctx.state, ctx.channel.unwrap(), user), want);
        }
    }
}
