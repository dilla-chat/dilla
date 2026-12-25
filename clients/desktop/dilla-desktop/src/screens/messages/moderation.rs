//! The moderated removal's dialog and its status line (Task 28 wave 2, lane A): the `Dialog` of Conversation.tsx titled
//! `shell.moderation.removeTitle` and the `.d-moderation-evidence-status` line under the log. The flow itself is
//! `dilla_client::features::moderation` (`remove_message`, `resolve_removal`, `send_removal_evidence`); the state is
//! [`super::ui::Moderating`].

use dilla_client::features::moderation::Refusal;
use gpui::{
    AnyElement, App, Entity, InteractiveElement, IntoElement, ParentElement, Styled, Window, div,
};
use gpui_component::input::Textarea;

use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::dialog::{Dialog, DialogKind};
use dilla_desktop_ui::icon::Icon;
use dilla_desktop_ui::icon_names::IconName;
use dilla_desktop_ui::text::{Face, chromium_baseline, flow_paragraph, line, paragraph, wrap};
use dilla_desktop_ui::tokens::{color, font, text};

use super::css::len;
use super::ui::{MessageUi, ModPhase, Moderating};
use crate::strings::t;

/// The reason's `<textarea>` as Chromium lays out one no stylesheet touches (`rows=2`, `cols=20`, the UA's 13.333px
/// monospace, its scrollbar gutter, 2px padding in a 1px edge): a 201 x 42 box, filled `#3b3b3b` in a `#858585` edge (the
/// UA's dark form colours), its text white. These are the engine's own box, not the app's CSS (no rule styles the
/// web's `<textarea>`), so they are the UA's numbers, each derived below (review A M3).
mod textarea {
    /// The UA's `<textarea>` attributes the web leaves at their defaults.
    pub const ROWS: f32 = 2.0;
    /// `padding: 2px` on each side, in a `1px` edge.
    pub const PADDING: f32 = 2.0;
    pub const BORDER: f32 = 1.0;
    /// The content width Chromium gives `cols=20` (`LayoutTextControlMultiLine`: 20 × the UA monospace face's average
    /// advance at 13.333px, plus the scrollbar gutter it reserves), read from the reference's box: the face's metrics are
    /// the engine's, not a length any stylesheet names.
    pub const CONTENT_WIDTH: f32 = 195.0;
    pub const WIDTH: f32 = CONTENT_WIDTH + 2.0 * (PADDING + BORDER);
    /// rows × the line, 2 × 2px padding, 2 × 1px edge: 2 × 18 + 4 + 2.
    pub const HEIGHT: f32 = ROWS * LINE + 2.0 * (PADDING + BORDER);
    pub const SIZE: f32 = 13.333;
    /// The UA's `line-height: normal` for its monospace face.
    pub const LINE: f32 = 18.0;
    pub const FILL: u32 = 0x3b3b3b;
    pub const EDGE: u32 = 0x858585;
}

/// The dialog while a removal is asked for, being sent, or shows its result; `None` otherwise (or once closed on an
/// unsettled result: [`status_line`] shows it then).
pub fn dialog(ui: &Entity<MessageUi>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let s = ui.read(cx);
    let m = s.moderating.as_ref().filter(|m| m.open)?;
    let width = DialogKind::Form.body_width(f32::from(window.viewport_size().width));
    let phase = m.phase;
    let body = body(m, width);
    let footer = footer(ui, m, cx);
    let close = ui.clone();
    let close_label = if phase == ModPhase::Sending {
        t("shell.moderation.submitting")
    } else {
        t("shell.delete.cancel")
    };
    Some(
        Dialog::new(
            "message-moderate",
            t("shell.moderation.removeTitle"),
            close_label,
        )
        .body(body)
        .footer(footer)
        .can_close(phase != ModPhase::Sending)
        .on_close(move |_, cx| close.update(cx, |ui, cx| ui.close_moderate(cx)))
        .into_any_element(),
    )
}

/// `--text-ui` `--fg-2` paragraphs at the body's width.
fn para(text: &str, width: f32) -> gpui::Div {
    div().flex().flex_col().children(paragraph(
        text,
        text::UI,
        dilla_desktop_ui::text::root_line_height(text::UI),
        color::FG_2,
        width,
    ))
}

fn body(m: &Moderating, width: f32) -> AnyElement {
    let lh = dilla_desktop_ui::text::root_line_height(text::UI);
    match m.phase {
        ModPhase::Confirm => {
            // `<p>` margins are 1em of the body's 12px; the first and last child lose their outer ones.
            let gap = f32::from(text::UI);
            div()
                .flex()
                .flex_col()
                .gap(len(gap))
                .child(para(t("shell.moderation.removeBody"), width))
                .child(reason_label(m))
                .child(excerpt_line(&m.excerpt, width, lh))
                .children(m.refused.map(refused_line))
                .into_any_element()
        }
        ModPhase::Sending => para(t("shell.moderation.submitting"), width).into_any_element(),
        ModPhase::Result => para(t(m.result_key()), width).into_any_element(),
    }
}

/// Why the last attempt was refused, as the pins dialog says its failed read (`settings::CouldNotLoad`: the triangle and
/// the sentence in `--danger`, an alert), without its card and Retry: Remove is the way to try again.
fn refused_line(why: Refusal) -> AnyElement {
    let said = t(why.key());
    let lh = dilla_desktop_ui::text::root_line_height(text::SM);
    div()
        .id("message-moderate-refused")
        .a11y(Role::Alert, said)
        .live(Live::Assertive)
        .flex()
        .items_start()
        .gap(len(8.0))
        .child(
            div().h(len(lh)).flex().items_center().child(
                Icon::new(IconName::TriangleAlert)
                    .size(len(14.0))
                    .color(color::DANGER),
            ),
        )
        .child(
            div().flex_1().min_w_0().child(
                flow_paragraph(said, text::SM, lh, color::DANGER).weight(font::WEIGHT_LABEL),
            ),
        )
        .into_any_element()
}

/// `<label>Reason (required)<textarea/></label>`: the label's text, then the textarea on the same line. The textarea is
/// an inline-block whose bottom edge sits on the line's baseline, so the line box is the textarea's height plus the text's
/// depth below its baseline (`line_height - chromium_baseline`).
fn reason_label(m: &Moderating) -> AnyElement {
    use textarea::*;
    let lh = dilla_desktop_ui::text::root_line_height(text::UI);
    let depth = lh - chromium_baseline(Face::Mono, f32::from(text::UI), lh);
    div()
        .flex()
        .items_end()
        .child(line(
            t("shell.moderation.reason"),
            text::UI,
            lh,
            color::FG_2,
        ))
        .child(
            div().pb(len(depth)).child(crate::tracked_box(
                "moderation-reason",
                div()
                    .w(len(WIDTH))
                    .h(len(HEIGHT))
                    .border_1()
                    .border_color(gpui::rgb(EDGE))
                    .bg(gpui::rgb(FILL))
                    .text_color(gpui::white())
                    .overflow_hidden()
                    .child(super::textarea_origin(
                        Textarea::new(&m.reason)
                            .aria_label(t("shell.moderation.reason"))
                            .appearance(false)
                            .text_size(len(SIZE))
                            .line_height(len(LINE))
                            .w(len(WIDTH - 2.0 + super::TEXTAREA_WRAP_EXTRA))
                            .h(len(HEIGHT - 2.0)),
                    )),
            )),
        )
        .into_any_element()
}

/// `<p><strong>Message excerpt:</strong> {excerpt}</p>`, wrapped at the body's width at its glyphs' widths (an excerpt may
/// hold emoji); the label is bold.
fn excerpt_line(excerpt: &str, width: f32, lh: f32) -> AnyElement {
    let label = t("shell.moderation.excerptLabel");
    let shown = if excerpt.is_empty() {
        t("shell.moderation.emptyExcerpt")
    } else {
        excerpt
    };
    let whole = format!("{label} {shown}");
    let mut taken = 0usize;
    let label_chars = label.chars().count();
    let mut col = div().flex().flex_col();
    // The excerpt's lines are one wrapped paragraph.
    let group = dilla_desktop_ui::text::next_group();
    for l in wrap(&whole, text::UI, width) {
        let n = l.chars().count();
        let bold = label_chars.saturating_sub(taken).min(n);
        taken += n;
        let (head, tail): (String, String) = (
            l.chars().take(bold).collect(),
            l.chars().skip(bold).collect(),
        );
        let mut row = div().flex();
        if !head.is_empty() {
            row = row.child(
                line(head, text::UI, lh, color::FG_2)
                    .weight(gpui::FontWeight::BOLD)
                    .group(group),
            );
        }
        if !tail.is_empty() {
            row = row.child(line(tail, text::UI, lh, color::FG_2).group(group));
        }
        col = col.child(row);
    }
    col.into_any_element()
}

/// The footer's action: Remove (danger; blocked, `aria-disabled`, on a blank or too long reason, where it does nothing), the
/// blocked "Submitting…", Done once the evidence is stored, else the retry that fits.
fn footer(ui: &Entity<MessageUi>, m: &Moderating, cx: &App) -> AnyElement {
    let button = match m.phase {
        ModPhase::Confirm => {
            let ui = ui.clone();
            let blocked = !m.can_remove(cx);
            Button::new(
                "message-moderate-confirm",
                t("shell.moderation.removeConfirm"),
            )
            .variant(ButtonVariant::Danger)
            .size(ButtonSize::Dialog)
            .blocked(blocked)
            .on_click(move |_, window, cx| {
                ui.update(cx, |ui, cx| ui.remove_for_everyone(window, cx));
            })
        }
        ModPhase::Sending => {
            Button::new("message-moderate-confirm", t("shell.moderation.submitting"))
                .size(ButtonSize::Dialog)
                .blocked(true)
        }
        ModPhase::Result if m.settled() => {
            let ui = ui.clone();
            Button::new("message-moderate-confirm", t("shell.moderation.done"))
                .size(ButtonSize::Dialog)
                .on_click(move |_, _, cx| ui.update(cx, |ui, cx| ui.close_moderate(cx)))
        }
        ModPhase::Result => {
            let ui = ui.clone();
            Button::new("message-moderate-confirm", t(m.retry_key()))
                .variant(ButtonVariant::Danger)
                .size(ButtonSize::Dialog)
                .on_click(move |_, _, cx| ui.update(cx, |ui, cx| ui.retry_moderation(cx)))
        }
    };
    crate::tracked_box("message-moderate-confirm", button).into_any_element()
}

/// Conversation.tsx `.d-moderation-evidence-status`: a result the dialog was closed on before it settled, with its retry
/// (or Done), under the log. `None` when there is none.
pub fn status_line(ui: &Entity<MessageUi>, cx: &App) -> Option<AnyElement> {
    let m = ui.read(cx).moderating.as_ref()?;
    if m.open || m.phase != ModPhase::Result {
        return None;
    }
    let action = if m.settled() {
        let ui = ui.clone();
        Button::new("moderation-status-action", t("shell.moderation.done"))
            .on_click(move |_, _, cx| ui.update(cx, |ui, cx| ui.close_moderate(cx)))
    } else {
        let ui = ui.clone();
        Button::new("moderation-status-action", t(m.retry_key()))
            .on_click(move |_, _, cx| ui.update(cx, |ui, cx| ui.retry_moderation(cx)))
    };
    // Review A M2: `.d-moderation-evidence-status` has no rule, so it is the UA's block `div` (no padding) holding a `<p>`
    // with its 1em block margins (`text::UI`), then the Button on its own line.
    Some(
        div()
            .flex()
            .flex_col()
            .child(div().my(text::UI).child(line(
                t(m.result_key()),
                text::UI,
                dilla_desktop_ui::text::root_line_height(text::UI),
                color::FG_2,
            )))
            .child(div().flex().child(action))
            .into_any_element(),
    )
}

#[cfg(test)]
mod refusal_tests {
    use super::*;
    use crate::screens::shell::{Clock, ShellView};
    use crate::slots::SlotCx;
    use dilla_client::features::moderation::{Evidence, Refusal, Removal, RemovalOutcome};
    use dilla_client::state::{
        AppState, Channel, ChannelGroupState, ChannelId, Community, CommunityId, MessageId,
        TimelineItem, TimelineItemState, UserId,
    };
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use std::sync::Arc;

    const NOT_ALLOWED: &str = "You can\u{2019}t remove this message. Your role must be above the author\u{2019}s, and you need Manage messages in this channel.";
    const GONE: &str =
        "This message is already gone, or you can no longer see the channel. Nothing was removed.";
    const CLOCK: &str = "This device’s clock was ahead when you signed in, so it can’t remove messages yet. Nothing was removed. If the clock was an hour ahead, try again an hour after you signed in.";
    const OTHER: &str = "The server refused this. Nothing was removed. Try again.";

    /// A shell on one channel, and the messages area's state.
    fn shell(cx: &mut TestAppContext) -> (SlotCx, Entity<MessageUi>, &mut VisualTestContext) {
        cx.update(crate::install);
        let mut s = AppState::default();
        s.account.user_id = Some(UserId([5; 16]));
        s.communities.push(Community {
            id: CommunityId([1; 16]),
            name: "Midgard".into(),
            owner: UserId([5; 16]),
            policy_version: 0,
        });
        s.channels = vec![Channel {
            id: ChannelId([2; 16]),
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
        let ctx = SlotCx {
            state: Arc::new(s),
            community: Some(CommunityId([1; 16])),
            channel: Some(ChannelId([2; 16])),
            ..SlotCx::default()
        };
        let state = ctx.state.clone();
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
        let ui = vcx
            .update(|window, cx| super::super::ui::handle(window, cx))
            .expect("the messages area's ui");
        (ctx, ui, vcx)
    }

    /// Asks to remove another person's message `n`.
    fn ask(ctx: &SlotCx, ui: &Entity<MessageUi>, n: u8, vcx: &mut VisualTestContext) {
        let item = TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: format!("m{n}"),
            state: TimelineItemState::Ok,
            reason: String::new(),
            sender_user: Some(UserId([6; 16])),
            sender_device: None,
            own: false,
            bot: false,
            ts: 1,
            body: "spam".into(),
            msg_id: Some(MessageId([n; 16])),
            seq: Some(u64::from(n)),
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        };
        vcx.update(|window, cx| {
            ui.update(cx, |ui, cx| ui.ask_moderate(ctx, &item, "spam", window, cx));
        });
        vcx.run_until_parked();
    }

    /// The person types `text` into the reason.
    fn type_reason(text: &str, vcx: &mut VisualTestContext) {
        let field = vcx.debug_bounds("moderation-reason").expect("the reason");
        vcx.simulate_click(field.center(), Modifiers::none());
        vcx.simulate_input(text);
        vcx.run_until_parked();
    }

    /// The attempt being sent is answered with `removal`.
    fn answer(ui: &Entity<MessageUi>, removal: Removal, vcx: &mut VisualTestContext) {
        vcx.update(|_, cx| {
            ui.update(cx, |ui, cx| {
                let m = ui.moderating.as_mut().expect("the dialog");
                m.phase = ModPhase::Sending;
                m.take(RemovalOutcome {
                    removal,
                    proof_request_id: [7; 16],
                    evidence_request_id: None,
                    evidence: Evidence::Unknown,
                });
                cx.notify();
            });
        });
        vcx.run_until_parked();
    }

    /// What a screen reader is alerted to, in the frame now drawn.
    fn alerts(vcx: &mut VisualTestContext) -> Vec<String> {
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window
                .a11y_tree_update()
                .expect("a frame with accessibility on")
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == gpui::accesskit::Role::Alert)
                .filter_map(|(_, n)| n.label().map(str::to_owned))
                .collect()
        })
    }

    fn reason(ui: &Entity<MessageUi>, vcx: &mut VisualTestContext) -> String {
        vcx.update(|_, cx| {
            let ui = ui.read(cx);
            let m = ui.moderating.as_ref().expect("the dialog is open");
            assert!(m.open && m.phase == ModPhase::Confirm, "it asks again");
            m.reason_text(cx).to_string()
        })
    }

    #[gpui::test]
    fn a_refusal_says_why_and_keeps_the_reason(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        ask(&ctx, &ui, 3, vcx);
        type_reason("rude", vcx);
        assert!(alerts(vcx).is_empty(), "nothing was refused yet");
        for (why, said) in [
            (Refusal::NotAllowed, NOT_ALLOWED),
            (Refusal::Gone, GONE),
            (Refusal::Clock, CLOCK),
            (Refusal::Other, OTHER),
        ] {
            answer(&ui, Removal::Rejected(why), vcx);
            assert_eq!(alerts(vcx), [said], "{why:?}");
            assert_eq!(reason(&ui, vcx), "rude", "{why:?}: the reason is kept");
        }
    }

    /// The retry of an outcome that was unknown ends in the same line.
    #[gpui::test]
    fn a_refused_retry_says_why(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        ask(&ctx, &ui, 3, vcx);
        type_reason("rude", vcx);
        answer(&ui, Removal::Unknown, vcx);
        assert!(alerts(vcx).is_empty(), "an unknown outcome is no refusal");
        answer(&ui, Removal::Rejected(Refusal::NotAllowed), vcx);
        assert_eq!(alerts(vcx), [NOT_ALLOWED]);
        assert_eq!(reason(&ui, vcx), "rude");
    }

    /// The other answer of a retry: the removal landed and its evidence is stored, so the dialog says removed and is done.
    #[gpui::test]
    fn a_retry_that_finds_the_removal_done_says_removed(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        ask(&ctx, &ui, 3, vcx);
        type_reason("rude", vcx);
        answer(&ui, Removal::Unknown, vcx);
        vcx.update(|_, cx| {
            ui.update(cx, |ui, _| {
                let m = ui.moderating.as_mut().unwrap();
                assert_eq!(m.result_key(), "shell.moderation.removalUnknown");
                m.phase = ModPhase::Sending;
                m.take(RemovalOutcome {
                    removal: Removal::Accepted,
                    proof_request_id: [7; 16],
                    evidence_request_id: Some([8; 16]),
                    evidence: Evidence::Accepted,
                });
                assert_eq!(m.result_key(), "shell.moderation.evidenceSent");
                assert!(m.settled());
            });
        });
    }

    #[gpui::test]
    fn typing_or_a_new_attempt_clears_the_line(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        ask(&ctx, &ui, 3, vcx);
        type_reason("rude", vcx);
        answer(&ui, Removal::Rejected(Refusal::Other), vcx);
        assert_eq!(alerts(vcx), [OTHER]);
        type_reason("!", vcx);
        assert!(alerts(vcx).is_empty(), "typing clears it");

        answer(&ui, Removal::Rejected(Refusal::Other), vcx);
        assert_eq!(alerts(vcx), [OTHER]);
        // No client runs here: the new attempt sends nothing and goes straight back to the reason, without the old line.
        let remove = vcx
            .debug_bounds("message-moderate-confirm")
            .expect("Remove is drawn");
        vcx.simulate_click(remove.center(), Modifiers::none());
        vcx.run_until_parked();
        assert!(alerts(vcx).is_empty(), "a new attempt clears it");
    }

    /// Review Focus 5: the line belongs to its attempt. Another message's dialog, or the same message asked about again,
    /// never shows it, not even when the first attempt is answered after the dialog was replaced.
    #[gpui::test]
    fn another_dialog_never_shows_the_line(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        ask(&ctx, &ui, 3, vcx);
        type_reason("rude", vcx);
        answer(&ui, Removal::Rejected(Refusal::Gone), vcx);
        assert_eq!(alerts(vcx), [GONE]);
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(ui.read_with(vcx, |ui, _| ui.moderating.is_none()), "closed");
        for n in [4, 3] {
            ask(&ctx, &ui, n, vcx);
            assert!(alerts(vcx).is_empty(), "message {n}");
        }
        // The dialog now asks; no attempt of its own is being sent.
        vcx.update(|_, cx| {
            ui.update(cx, |ui, _| {
                let m = ui.moderating.as_mut().unwrap();
                m.take(RemovalOutcome {
                    removal: Removal::Rejected(Refusal::Gone),
                    proof_request_id: [7; 16],
                    evidence_request_id: None,
                    evidence: Evidence::Unknown,
                });
            });
        });
        assert!(alerts(vcx).is_empty(), "an earlier attempt's late answer");
    }
}
