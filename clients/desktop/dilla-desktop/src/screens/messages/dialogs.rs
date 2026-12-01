//! The messages area's dialogs: the delete confirmation and the pins list (packages/ui `PinsDialog`, web
//! `conversation/Pins.tsx` and the delete `Dialog` of `Conversation.tsx`). They are drawn over the whole window, so the
//! shell hosts them with the other overlays (`slots::overlays` calls [`overlays`]).

use dilla_client::state::{AppState, ChannelId, Member, MessageId};
use gpui::{AnyElement, App, IntoElement, ParentElement, Styled, Window, div};

use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::dialog::Dialog;
use dilla_desktop_ui::text::{line, paragraph, wrap_mono};
use dilla_desktop_ui::tokens::{color, font, text};

use super::actions::{failure_code, report_failure};
use super::moderation;
use super::ui::{self, handle};
use crate::format;
use crate::screens::messages::css::len;
use crate::slots::SlotCx;
use crate::strings::{t, tf};

/// The dialogs the state asks for, in paint order: the delete confirmation, then the pins. They draw with what the
/// timeline was last drawn with.
pub fn overlays(window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let Some(ui) = handle(window, cx) else {
        return Vec::new();
    };
    let Some(ctx) = ui.read(cx).ctx.clone() else {
        return Vec::new();
    };
    let ctx = &ctx;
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
        out.push(pins_dialog(ctx, channel, &ui, window));
    }
    if let Some(dialog) = moderation::dialog(&ui, window, cx) {
        out.push(dialog);
    }
    out
}

fn name_of(
    state: &AppState,
    channel: ChannelId,
    user: Option<dilla_client::state::UserId>,
) -> String {
    let members: &[Member] = state
        .channel(channel)
        .and_then(|c| state.members.get(&c.community_id))
        .map_or(&[], Vec::as_slice);
    user.and_then(|u| members.iter().find(|m| m.user_id == u))
        .map_or_else(
            || t("shell.status.unknown").to_owned(),
            |m| {
                if m.display.is_empty() {
                    m.username.clone()
                } else {
                    m.display.clone()
                }
            },
        )
}

fn pins_dialog(
    ctx: &SlotCx,
    channel: ChannelId,
    ui: &gpui::Entity<ui::MessageUi>,
    _window: &mut Window,
) -> AnyElement {
    let state = &ctx.state;
    let name = state
        .channel(channel)
        .map_or_else(String::new, |c| c.name.clone());
    let pins = state
        .messages
        .pins
        .get(&channel)
        .cloned()
        .unwrap_or_default();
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
    if pins.is_empty() {
        list = list.child(
            div()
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
        let author = name_of(state, channel, pin.sender_user);
        let by = tf(
            "shell.pins.by",
            &[("name", &name_of(state, channel, Some(pin.pinned_by)))],
        );
        let when = pin_time(pin.ts, ctx.clock);
        let lh = dilla_desktop_ui::text::root_line_height(text::SM);
        let excerpt_group = dilla_desktop_ui::text::next_group();
        let text_lines: Vec<_> = pin_preview(
            &pin.excerpt,
            dilla_desktop_ui::text::columns(text::SM, 480.0 - 32.0),
        )
        .into_iter()
        .map(|l| line(l, text::SM, lh, color::FG_BODY).group(excerpt_group))
        .collect();
        // Pins.tsx: `canUnpin === false` hides the unpin buttons (the reader may not pin here).
        let unpin = can_unpin.then(|| {
            let msg = pin.msg_id;
            Button::new(("pins-unpin", n), t("shell.message.unpin"))
                .variant(ButtonVariant::Ghost)
                .on_click(move |_, window, cx| unpin_from_pins(channel, msg, window, cx))
        });
        let jump = {
            let msg = pin.msg_id;
            Button::new(("pins-jump", n), t("shell.pins.jump"))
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

/// The pins dialog's Unpin on the pin of `msg` in `channel`: the pin goes and the list is read again; the dialog stays.
/// A refused unpin is the command error toast.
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
        let reload = client.messages().load_pins(channel);
        let id = window.window_handle().window_id();
        cx.spawn(async move |cx| {
            let code = failure_code(&done.await);
            let _ = reload.await;
            cx.update(|cx| report_failure(id, code, cx));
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

/// A pin's preview (Task 9): the message's own line breaks kept, wrapped to `columns`, at most [`PIN_PREVIEW_LINES`]
/// lines; when there is more, the last shown line ends in "…" (within `columns`).
pub fn pin_preview(text: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(2);
    // A bounded read: a very long message needs no more than the lines it can show.
    let bounded: String = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .take(columns * PIN_PREVIEW_LINES * 4)
        .collect();
    let mut lines = wrap_mono(bounded.trim_end_matches('\n'), columns);
    let cut = text.chars().count() > bounded.chars().count();
    if lines.len() > PIN_PREVIEW_LINES || (cut && lines.len() == PIN_PREVIEW_LINES) {
        lines.truncate(PIN_PREVIEW_LINES);
        if let Some(last) = lines.last_mut() {
            let kept: String = last.trim_end().chars().take(columns - 1).collect();
            *last = format!("{kept}…");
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

    const PIN: u64 = dilla_client::features::roles::perm::PIN_MESSAGES as u64;

    /// Task 9: a pin's preview keeps the message's line breaks and shows at most three lines, the last ending in "…".
    #[test]
    fn a_pin_preview_keeps_line_breaks_up_to_three_lines() {
        assert_eq!(pin_preview("one\ntwo", 20), ["one", "two"]);
        assert_eq!(pin_preview("one\r\ntwo\r\n", 20), ["one", "two"]);
        assert_eq!(
            pin_preview("a\n\nb", 20),
            ["a", "", "b"],
            "a blank line stays"
        );
        assert_eq!(
            pin_preview("one\ntwo\nthree\nfour", 20),
            ["one", "two", "three…"]
        );
        // A long line wraps, and the three lines of a longer text end in the ellipsis within the width.
        let long = pin_preview(&"word ".repeat(40), 10);
        assert_eq!(long.len(), 3);
        assert!(long[2].ends_with('…') && long[2].chars().count() <= 10);
        assert_eq!(pin_preview("short", 20), ["short"]);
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
            div().size_full().children(overlays(window, cx))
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
}
