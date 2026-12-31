//! The dialog that removes something for everyone, with a reason for the moderation log, and the line under the log that
//! tells of a removal whose end is not known yet. The flow itself is `dilla_client::features::moderation`
//! (`remove_message`, `resolve_removal`, `send_removal_evidence`); the state is [`super::ui::Moderating`].
//!
//! The message's words are shown here, so that the moderator sees it is the right one. They go nowhere.

use std::cell::RefCell;

use dilla_client::features::moderation::{Evidence, REMOVAL_REASON_MAX_BYTES, Refusal, Removal};
use dilla_client::state::messages::KeptFiles;
use dilla_client::state::{AppState, ChannelId};
use gpui::{
    AnyElement, App, Context, Entity, EntityId, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    Window, div,
};

use dilla_desktop_ui::a11y::{Accessible, Live, Role, announce, paragraph as spoken};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::dialog::{Dialog, DialogKind, InitialFocus};
use dilla_desktop_ui::icon::Icon;
use dilla_desktop_ui::icon_names::IconName;
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::text::{flow_paragraph, line};
use dilla_desktop_ui::tokens::{color, font, radius, text};

use super::anew::{self, Edited};
use super::css::len;
use super::report::{NARROW, beside, is_long, quoted, quoted_on};
use super::ui::{FilesOf, MessageUi, ModPhase, Moderating, RemovalSubject, Room};
use crate::screens::bytes_field::BytesField;
use crate::strings::{t, tf};

const LINE: f32 = 18.0;
const SMALL: f32 = 16.0;
/// The padding of a note's box, on both sides.
const NOTICE_X: f32 = 12.0;

/// The dialog while a removal is asked for, being sent, or shows its result; `None` otherwise (or once closed on an
/// unsettled result: [`status_line`] shows it then).
pub fn dialog(ui: &Entity<MessageUi>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let logged = ui.update(cx, |ui, _| ui.say_of_the_log());
    let m = (ui.read(cx).moderating.as_ref()).filter(|m| m.open)?;
    let (field, cancel) = (m.reason.focus_handle(cx), m.cancel.clone());
    if !logged && m.phase == ModPhase::Confirm && field.is_focused(window) {
        // The log went while the person typed, and the field with it.
        window.defer(cx, move |window, cx| cancel.focus(window, cx));
    }
    let m = (ui.read(cx).moderating.as_ref()).filter(|m| m.open)?;
    let close = ui.clone();
    let on_close = move |window: &mut Window, cx: &mut App| {
        close.update(cx, |ui, cx| ui.close_moderate(window, cx));
    };
    let title = match m.phase {
        ModPhase::Result if m.removal == Some(Removal::Unknown) => "shell.moderation.unknownTitle",
        ModPhase::Result => "shell.moderation.doneTitle",
        ModPhase::Gone => "shell.moderation.goneTitle",
        _ => "shell.moderation.removeTitle",
    };
    let dialog = Dialog::new(
        "message-moderate",
        t(m.word(title)),
        t("shell.delete.cancel"),
    )
    .close_handle(&m.cancel)
    .on_close(on_close);
    let act = crate::tracked_focus("message-moderate-confirm", &m.act, action(ui, m, cx));
    let dialog = match m.phase {
        ModPhase::Confirm => {
            let width = DialogKind::Form.body_width(f32::from(window.viewport_size().width));
            let why = blocked_why(m, cx);
            let first = if logged { field } else { m.cancel.clone() };
            let dialog = dialog
                .initial_focus(InitialFocus::Handle(first))
                .body(asking(m, width, logged, cx));
            match why {
                Some(why) => dialog.footer_lead(line(
                    why,
                    text::XS,
                    dilla_desktop_ui::text::root_line_height(text::XS),
                    color::FG_2,
                )),
                None => dialog,
            }
        }
        ModPhase::Sending => dialog
            .width(NARROW)
            .can_close(false)
            .initial_focus(InitialFocus::Handle(m.text.clone()))
            .body(sending(m)),
        ModPhase::Result => dialog
            .width(NARROW)
            .show_default_close(false)
            .initial_focus(InitialFocus::Handle(m.act.clone()))
            .body(result(m)),
        ModPhase::Gone => dialog
            .width(NARROW)
            .show_default_close(false)
            .initial_focus(InitialFocus::Handle(m.act.clone()))
            .body(status(
                "message-moderate-gone",
                t(m.word(Refusal::Gone.key())),
                IconName::Info,
                color::FG,
            )),
    };
    Some(dialog.footer(act).into_any_element())
}

/// What the removal does, in the words of the dialog; a file's name stands out.
fn intro(m: &Moderating, width: f32) -> AnyElement {
    let files = match &m.subject {
        RemovalSubject::Message(files) => files,
        RemovalSubject::File(file) => {
            let words = tf(
                "shell.moderation.removeBody.file",
                &[
                    ("size", &file.size),
                    ("author", &file.author),
                    ("channel", &m.place),
                    ("name", &file.name),
                ],
            );
            let drawn = super::bold_paragraph(
                &words,
                0..file.name.chars().count(),
                (color::FG_2, font::WEIGHT_BODY),
                (color::FG, font::WEIGHT_LABEL),
                LINE,
                width,
            );
            return spoken(words, drawn).into_any_element();
        }
    };
    // The words of an edited message are in the note above; of one paragraph is left what Remove does to them.
    let edited = m.edited == Edited::Shown;
    let does = if edited {
        "shell.moderation.removeBody.version"
    } else {
        "shell.moderation.removeBody"
    };
    let files = match files {
        FilesOf::None => None,
        FilesOf::GoToo => Some("shell.moderation.removeBody.files"),
        FilesOf::Stay => Some("shell.moderation.removeBody.filesStay"),
    };
    let copies = edited.then_some("shell.moderation.copies");
    let more = files.into_iter().chain(copies).map(t);
    let does = tf(does, &[("channel", &m.place)]);
    para(more.fold(does, |all, one| format!("{all} {one}")))
}

fn para(words: String) -> AnyElement {
    spoken(
        words.clone(),
        flow_paragraph(words, text::UI, LINE, color::FG_2),
    )
    .into_any_element()
}

/// What a dialog has to say that is no failure, in a box of its own, read out as it comes.
fn notice(id: &'static str, said: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .a11y(Role::Alert, said)
        .live(Live::Assertive)
        .flex()
        .flex_col()
        .gap(len(8.0))
        .px(len(NOTICE_X))
        .py(len(10.0))
        .rounded(radius::LG)
        .border_1()
        .border_color(color::HAIRLINE_2)
        .bg(color::SURFACE_2)
        .child(beside(
            IconName::Info,
            color::FG_2,
            said.to_owned(),
            color::FG,
        ))
}

fn asking(m: &Moderating, width: f32, logged: bool, cx: &App) -> AnyElement {
    let small =
        |words: &'static str| spoken(words, flow_paragraph(words, text::XS, SMALL, color::FG_2));
    let words = m.excerpt.as_ref().map(|words| match words.as_str() {
        "" => SharedString::from(t("shell.moderation.emptyExcerpt")),
        words => words.to_owned().into(),
    });
    let edited = m.edited == Edited::Shown;
    // The new words stand with the note that says so, and nowhere else.
    let (anew, words) = if edited { (words, None) } else { (None, words) };
    let note = m.note().map(|note| match anew {
        Some(words) => {
            let inside = width - 2.0 * NOTICE_X - 2.0;
            let quote = quoted_on(color::SURFACE, &words, is_long(&words, inside));
            notice("message-moderate-note", t(note))
                .track_focus(&m.note)
                .focus_visible(|s| s.shadow(focus_ring()))
                .child(spoken(words, quote))
                .into_any_element()
        }
        None => anew::note_line("message-moderate-note", t(note).to_owned()),
    });
    let copies = (!edited).then(|| para(t("shell.moderation.copies").to_owned()));
    let kept = small(t(m.word(if logged {
        "shell.moderation.reason.kept"
    } else {
        "shell.moderation.reason.noLog.unasked"
    })));
    // Nobody is asked for a reason that nothing keeps.
    let reason = logged.then(|| crate::tracked_box("moderation-reason", reason_field(m, cx)));
    let refused = m.refused.map(|why| {
        if m.stays() {
            notice("message-moderate-refused", t(m.word(why.key()))).into_any_element()
        } else {
            refused_line(m, why)
        }
    });
    div()
        .flex()
        .flex_col()
        .gap(len(12.0))
        .children(note)
        .child(intro(m, width))
        .children(copies)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(len(6.0))
                .children(reason)
                .child(kept),
        )
        .children(words.map(|words| {
            div()
                .flex()
                .flex_col()
                .gap(len(6.0))
                .child(small(t("shell.moderation.excerptLabel")))
                .child(spoken(
                    words.clone(),
                    quoted(&words, is_long(&words, width)),
                ))
                .child(small(t("shell.moderation.shownHere")))
        }))
        .children(refused)
        .into_any_element()
}

fn reason_field(m: &Moderating, cx: &App) -> BytesField {
    let reason = m.reason_text(cx);
    let over = reason.len() > REMOVAL_REASON_MAX_BYTES;
    BytesField {
        id: "message-moderate-reason".into(),
        label: t("shell.moderation.reason"),
        named: t("shell.moderation.reason.said").to_owned(),
        field: m.reason.clone(),
        count: Room::of(&reason).said(),
        tone: if over { color::DANGER } else { color::FG },
        read: true,
        height: BytesField::TWO_LINES,
    }
}

/// Why Remove does nothing yet.
pub(super) fn blocked_why(m: &Moderating, cx: &App) -> Option<&'static str> {
    // The note over the message says it then.
    if m.can_remove(cx) || m.edited == Edited::Waiting {
        return None;
    }
    if m.stays() {
        return Some(t("shell.moderation.fileStays"));
    }
    let long = m.reason_text(cx).len() > REMOVAL_REASON_MAX_BYTES;
    Some(t(m.word(if long {
        "shell.moderation.reason.shorten"
    } else {
        "shell.moderation.reason.add"
    })))
}

/// The wait for an answer. Both buttons are off, so the focus is on its one line.
fn sending(m: &Moderating) -> AnyElement {
    let said = t("shell.moderation.submitting");
    let stays = t("report.sending.body");
    div()
        .flex()
        .flex_col()
        .gap(len(12.0))
        .child(
            div()
                .id("message-moderate-sending")
                .a11y(Role::Status, said)
                .live(Live::Polite)
                .track_focus(&m.text)
                .child(flow_paragraph(said, text::UI, LINE, color::FG)),
        )
        .child(spoken(
            stays,
            flow_paragraph(stays, text::UI, LINE, color::FG_2),
        ))
        .into_any_element()
}

/// A sentence beside its glyph, read out as it comes.
fn status(id: &'static str, said: &'static str, icon: IconName, tone: gpui::Hsla) -> AnyElement {
    let tint = match icon {
        IconName::TriangleAlert => color::WARN,
        _ => color::FG_2,
    };
    div()
        .id(id)
        .a11y(Role::Status, said)
        .live(Live::Polite)
        .child(beside(icon, tint, said.to_owned(), tone))
        .into_any_element()
}

/// The end: that it is removed, at once; under it what becomes of the reason, in a place that is there from the start, so
/// that nothing moves; and the files that stay.
fn result(m: &Moderating) -> AnyElement {
    let said = t(m.result_key());
    let Some(of_the_reason) = m.reason_key().map(t) else {
        return div()
            .id("message-moderate-result")
            .a11y(Role::Alert, said)
            .live(Live::Assertive)
            .child(beside(
                IconName::TriangleAlert,
                color::WARN,
                said.to_owned(),
                color::FG,
            ))
            .into_any_element();
    };
    let removed = div()
        .id("message-moderate-result")
        .a11y(Role::Status, said)
        .live(Live::Polite)
        .child(beside(
            IconName::Check,
            color::OK,
            said.to_owned(),
            color::FG,
        ));
    let icon = match m.evidence {
        _ if !m.logged.logged() || m.evidence == Some(Evidence::NoBot) => IconName::Info,
        None => IconName::History,
        Some(Evidence::Accepted) => IconName::Check,
        Some(_) => IconName::TriangleAlert,
    };
    let kept = m.kept.map(|k| kept_words(&[k], false)).unwrap_or_default();
    let stays = (!kept.is_empty()).then(|| {
        div()
            .flex()
            .flex_col()
            .gap(len(10.0))
            .pt(len(12.0))
            .border_t_1()
            .border_color(color::HAIRLINE)
            .children(
                (kept.into_iter()).map(|(id, words)| status(id, words, IconName::Info, color::FG)),
            )
    });
    div()
        .flex()
        .flex_col()
        .gap(len(12.0))
        .child(removed)
        .child(div().min_h(len(2.0 * LINE)).child(status(
            "message-moderate-reason-end",
            of_the_reason,
            icon,
            color::FG_2,
        )))
        .children(stays)
        .into_any_element()
}

/// Why files of removed messages stay on the host, each reason once: in the dialog that removed one, or `later`.
fn kept_words(kept: &[KeptFiles], later: bool) -> Vec<(&'static str, &'static str)> {
    let held = kept.iter().any(|k| k.shown_elsewhere).then_some((
        "moderation-file-held",
        if later {
            "shell.moderation.fileHeld.later"
        } else {
            "shell.moderation.fileHeld"
        },
    ));
    let anothers = kept.iter().any(|k| k.anothers).then_some((
        "moderation-file-anothers",
        if later {
            "shell.moderation.fileAnothers.later"
        } else {
            "shell.moderation.fileAnothers"
        },
    ));
    let both = [held, anothers].into_iter().flatten();
    both.map(|(id, words)| (id, t(words))).collect()
}

/// Under the log of `channel`: that files of messages removed there stay, until Done. Said by the dialog instead while that
/// is open.
pub fn kept_line(
    ui: &Entity<MessageUi>,
    state: &AppState,
    channel: ChannelId,
    cx: &App,
) -> Option<AnyElement> {
    let kept = ui.read(cx).files_kept(state, channel);
    if kept.is_empty() {
        return None;
    }
    let words = kept_words(&kept, true).into_iter().map(|(id, words)| {
        div()
            .id(id)
            .a11y(Role::Status, words)
            .live(Live::Polite)
            .child(flow_paragraph(words, text::UI, LINE, color::FG_2))
    });
    let ui = ui.clone();
    let done = Button::new("moderation-files-told", t("shell.moderation.done")).on_click(
        move |_, _, cx| {
            ui.update(cx, |ui, cx| ui.told_of_files(kept.iter().copied(), cx));
        },
    );
    Some(
        div()
            .flex()
            .flex_col()
            .gap(len(12.0))
            .my(text::UI)
            .children(words)
            .child(
                div()
                    .flex()
                    .child(crate::tracked_box("moderation-files-told", done)),
            )
            .into_any_element(),
    )
}

/// Why the last attempt was refused, as the pins dialog says its failed read (`settings::CouldNotLoad`: the triangle and
/// the sentence in `--danger`, an alert), without its card and Retry: Remove is the way to try again.
fn refused_line(m: &Moderating, why: Refusal) -> AnyElement {
    alert_line("message-moderate-refused", t(m.word(why.key())))
}

/// A failure in a dialog's own words, read out as it comes.
pub(super) fn alert_line(id: &'static str, said: impl Into<gpui::SharedString>) -> AnyElement {
    let said = said.into();
    let lh = dilla_desktop_ui::text::root_line_height(text::SM);
    div()
        .id(id)
        .a11y(Role::Alert, said.clone())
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

/// The footer's action: Remove, which says why while it can do nothing; then Done, or the way to go on when it is not known
/// that the removal or its reason arrived.
fn action(ui: &Entity<MessageUi>, m: &Moderating, cx: &App) -> Button {
    let ui = ui.clone();
    let button = |words| {
        Button::new("message-moderate-confirm", t(words))
            .size(ButtonSize::Dialog)
            .focus_handle(&m.act)
    };
    match m.phase {
        ModPhase::Confirm => {
            let why = blocked_why(m, cx);
            let remove = button("shell.moderation.removeConfirm")
                .variant(ButtonVariant::Danger)
                .disabled(m.edited == Edited::Waiting)
                .blocked(why.is_some());
            match why {
                Some(why) => remove
                    .described(why)
                    .on_click(move |_, window, cx| announce(why, window, cx)),
                None => remove.on_click(move |_, window, cx| {
                    ui.update(cx, |ui, cx| ui.remove_for_everyone(window, cx));
                }),
            }
        }
        ModPhase::Sending => button("shell.moderation.removeConfirm")
            .variant(ButtonVariant::Danger)
            .disabled(true),
        ModPhase::Gone => button("report.close").on_click(move |_, window, cx| {
            ui.update(cx, |ui, cx| ui.close_moderate(window, cx));
        }),
        ModPhase::Result if m.settled() || m.under_way() => button("shell.moderation.done")
            .variant(ButtonVariant::Accent)
            .on_click(move |_, window, cx| {
                ui.update(cx, |ui, cx| ui.close_moderate(window, cx));
            }),
        ModPhase::Result => button(m.retry_key())
            .variant(ButtonVariant::Outline)
            .on_click(move |_, window, cx| {
                ui.update(cx, |ui, cx| ui.retry_moderation(window, cx));
            }),
    }
}

/// The ways to go on with the removals `of`, whose dialogs are closed, by their words: Done where nothing is left to do, else
/// their retry, and beside it Dismiss while nobody knows whether the reason arrived. `m` is the last, and stands for all.
fn ways_on(
    ui: &Entity<MessageUi>,
    of: &[EntityId],
    m: &Moderating,
    ids: [&'static str; 2],
) -> Vec<(Button, &'static str)> {
    let way =
        |id, words, then: fn(&mut MessageUi, EntityId, &mut Window, &mut Context<MessageUi>)| {
            let (ui, of) = (ui.clone(), of.to_vec());
            let press = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                ui.update(cx, |ui, cx| {
                    for of in &of {
                        then(ui, *of, window, cx);
                    }
                });
            };
            (Button::new(id, t(words)).on_click(press), words)
        };
    if m.settled() {
        return vec![way(ids[0], "shell.moderation.done", MessageUi::put_away)];
    }
    let retry = way(ids[0], m.retry_key(), |ui, of, window, cx| {
        ui.take_up(of);
        ui.retry_moderation(window, cx);
    });
    let mut ways = vec![retry];
    if m.reason_missing() && in_doubt(m) {
        let dismiss = way(ids[1], "shell.moderation.dismiss", MessageUi::put_away);
        ways.push((dismiss.0.variant(ButtonVariant::Ghost), dismiss.1));
    }
    ways
}

/// Nobody knows whether the reason arrived.
fn in_doubt(m: &Moderating) -> bool {
    m.evidence == Some(Evidence::Unknown)
}

/// A removal in `channel` that the dialog was closed on before it was known: how it ended, with the way to go on, under the
/// log. One at a time. [`reasons_box`] has those whose reasons are not in the log.
pub fn status_line(ui: &Entity<MessageUi>, channel: ChannelId, cx: &App) -> Option<AnyElement> {
    let all = ui.read(cx);
    let says = |m: &&Moderating| m.channel == channel && m.untold() && !m.reason_missing();
    let m = all.moderating.iter().chain(&all.earlier).find(says)?;
    let id = "moderation-status-action";
    let ways = ways_on(ui, &[m.id()], m, [id, id]).into_iter();
    let of_the_reason = m.reason_key().map(|k| format!(" {}", t(k)));
    let said = t(m.result_key()).to_owned() + &of_the_reason.unwrap_or_default();
    Some(
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(("moderation-status", m.id()))
                    .my(text::UI)
                    .a11y(Role::Status, said.clone())
                    .live(Live::Polite)
                    .child(flow_paragraph(said, text::UI, LINE, color::FG_2)),
            )
            .child(
                div()
                    .flex()
                    .gap(len(8.0))
                    .children(ways.map(|(button, _)| crate::tracked_box(id, button))),
            )
            .into_any_element(),
    )
}

/// The greatest height of the rows in [`reasons_box`]: four and a half, so that a cut one says there is more.
const ROWS: f32 = 162.0;

#[derive(Default)]
pub struct ReasonsBox {
    /// How far its rows are scrolled.
    at: ScrollHandle,
    /// The row that had the focus when the box was last drawn.
    on: RefCell<Option<Row>>,
}

/// A row that has the focus: its last removal, its button with the focus, and its place.
#[derive(Clone)]
struct Row {
    of: EntityId,
    button: FocusHandle,
    at: usize,
}

impl ReasonsBox {
    /// The box is drawn with `rows`. Answers the place of the row that just got the focus. When one that had it is gone, and not into its
    /// dialog, the next has it, or the log.
    fn follow(
        &self,
        all: &MessageUi,
        rows: &[&[&Moderating]],
        window: &mut Window,
        cx: &mut App,
    ) -> Option<usize> {
        let on = rows.iter().enumerate().find_map(|(at, row)| {
            let mut buttons = row.iter().flat_map(|m| [&m.act, &m.cancel]);
            let button = buttons.find(|b| b.is_focused(window))?;
            Some(Row {
                of: row.last()?.id(),
                button: button.clone(),
                at,
            })
        });
        let had = self.on.replace(on.clone());
        let was = had.as_ref().map(|had| had.of);
        if let Some(on) = on {
            return (was != Some(on.of)).then_some(on.at);
        }
        let had = had.filter(|had| had.button.is_focused(window))?;
        if !all
            .moderating
            .as_ref()
            .is_some_and(|m| m.open && m.id() == had.of)
        {
            let next = rows.get(had.at).or(rows.last()).and_then(|row| row.last());
            let next = next.map(|m| m.act.clone());
            if let Some(to) = next.or_else(|| all.log_focus.clone()) {
                window.defer(cx, move |window, cx| to.focus(window, cx));
            }
        }
        None
    }
}

/// The box between the log of `channel` and the composer: what was removed there whose reasons are not in the log, or may not
/// be, in the log's order. A row for each message, and one for the files of one message that ended alike. A long list
/// scrolls under its heading.
pub fn reasons_box(
    ui: &Entity<MessageUi>,
    channel: ChannelId,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let entity = ui.clone();
    entity.update(cx, |all, cx| draw_box(ui, all, channel, window, cx))
}

fn draw_box(
    ui: &Entity<MessageUi>,
    all: &MessageUi,
    channel: ChannelId,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let mut missing: Vec<_> = (all.earlier.iter().chain(&all.moderating))
        .filter(|m| m.channel == channel && m.reason_missing())
        .collect();
    let of_a_message = |m: &Moderating| m.file().is_none();
    missing.sort_by_key(|m| (m.seq, of_a_message(m), in_doubt(m), m.settled()));
    let alike = |a: &&Moderating, b: &&Moderating| {
        let files = !of_a_message(a) && !of_a_message(b);
        files && a.seq == b.seq && a.evidence == b.evidence
    };
    let rows: Vec<&[&Moderating]> = missing.chunk_by(alike).collect();
    if let Some(n) = all.reasons.follow(all, &rows, window, cx) {
        all.reasons.at.scroll_to_item(n);
        // The list scrolls to the row in the frame after this one, and nothing else asks for that from inside a draw.
        window.defer(cx, |window, _| window.refresh());
    }
    let doubt = missing.iter().any(|m| in_doubt(m));
    let count = missing.len().to_string();
    let part = match missing.as_slice() {
        [] => return None,
        [_] if !doubt => {
            let says = tf(
                "shell.moderation.notArrived",
                &[("what", &name_of(&missing))],
            );
            let row = reason_row(ui, &missing, headed(says.clone()), 0);
            told("moderation-reasons", says, row)
        }
        _ => {
            let says = match (doubt, missing.len()) {
                (true, 1) => t("shell.moderation.notKnown").to_owned(),
                (true, _) => tf("shell.moderation.notKnown.many", &[("n", &count)]),
                (false, _) => tf("shell.moderation.notArrived.many", &[("n", &count)]),
            };
            // Where they differ, each row says how it is.
            let state = |row: &[&Moderating]| {
                let known = !row.iter().any(|m| in_doubt(m));
                doubt.then(|| {
                    t(if known {
                        "shell.moderation.notArrived.state"
                    } else {
                        "shell.moderation.notKnown.state"
                    })
                })
            };
            let names = rows.iter().map(|row| match state(row) {
                Some(state) => format!("{} \u{b7} {state}", name_of(row)),
                None => name_of(row),
            });
            let said = format!("{says} {}", names.collect::<Vec<_>>().join(", "));
            let id = "moderation-reasons-rows";
            let list =
                div()
                    .id(id)
                    .debug_selector(move || id.to_owned())
                    .mt(len(4.0))
                    .max_h(len(ROWS))
                    .overflow_y_scroll()
                    .track_scroll(&all.reasons.at)
                    .children(rows.iter().enumerate().map(|(n, row)| {
                        reason_row(ui, row, words_of(name_of(row), state(row)), n)
                    }));
            let whole = div().child(headed(says)).child(list);
            told("moderation-reasons", said, whole.into_any_element())
        }
    };
    let dismiss = t("shell.moderation.dismiss.what");
    let small = flow_paragraph(dismiss, text::XS, SMALL, color::FG_2);
    Some(
        div()
            .mt(len(8.0))
            .mb(len(8.0))
            .child(
                div()
                    .px(len(NOTICE_X))
                    .py(len(10.0))
                    .rounded(radius::LG)
                    .border_1()
                    .border_color(color::HAIRLINE_2)
                    .bg(color::SURFACE_2)
                    .child(part),
            )
            .children(doubt.then(|| {
                (div().px(len(NOTICE_X)).pt(len(6.0))).child(spoken(dismiss.to_owned(), small))
            }))
            .into_any_element(),
    )
}

/// "Björn's message from 11:05", or the files of it that were removed. A file's own name does not come back.
fn name_of(row: &[&Moderating]) -> String {
    let m = row[0];
    let count = row.len().to_string();
    let key = match (m.file(), row.len()) {
        (None, _) => "shell.moderation.notArrived.message",
        (_, 1) => "shell.moderation.notArrived.file",
        _ => "shell.moderation.notArrived.files",
    };
    tf(
        key,
        &[("n", &count), ("author", &m.author), ("time", &m.time)],
    )
}

/// The words of a row, and how it is with its reason, quieter. The dot stays with the name where the row is narrow.
fn words_of(name: String, state: Option<&'static str>) -> AnyElement {
    let words = |words: SharedString, tone| flow_paragraph(words, text::UI, LINE, tone);
    let dot = state.map(|_| (div().flex_none()).child(words("\u{b7}".into(), color::FG_2)));
    let name = (div().min_w_0().flex().gap(len(6.0)))
        .child(div().min_w_0().child(words(name.into(), color::FG)))
        .children(dot);
    (div().flex().flex_wrap().gap_x(len(6.0)))
        .child(name)
        .children(state.map(|s| words(s.into(), color::FG_2)))
        .into_any_element()
}

/// `says`, read out as it comes and as it changes, over `child`.
fn told(id: &'static str, says: String, child: AnyElement) -> AnyElement {
    div()
        .id(id)
        .a11y(Role::Status, says)
        .live(Live::Polite)
        .child(child)
        .into_any_element()
}

fn headed(says: String) -> AnyElement {
    beside(IconName::TriangleAlert, color::WARN, says, color::FG)
}

/// The box's row `n`: what was removed, in `words`, and the ways to go on with its reason.
fn reason_row(
    ui: &Entity<MessageUi>,
    row: &[&Moderating],
    words: AnyElement,
    n: usize,
) -> AnyElement {
    let name = name_of(row);
    let m = row[row.len() - 1];
    let of: Vec<_> = row.iter().map(|m| m.id()).collect();
    let ids =
        ["moderation-reason-action", "moderation-reason-dismiss"].map(|id| super::id_of(id, n));
    let ways = ways_on(ui, &of, m, ids).into_iter().zip(ids).enumerate();
    let ways = ways.map(|(at, ((button, label), id))| {
        let called = tf(
            "shell.moderation.notArrived.action",
            &[("action", t(label)), ("message", &name)],
        );
        // The list scrolls to the row that has the focus.
        let button = button.focus_handle([&m.act, &m.cancel][at]);
        crate::tracked_box(id, button.a11y_name(called))
    });
    let ways = div()
        .flex()
        .flex_none()
        .gap(len(8.0))
        .children(ways.collect::<Vec<_>>());
    // Why there is nothing to try again.
    let why = (m.reason_key().filter(|_| m.settled()))
        .map(|why| flow_paragraph(t(why), text::XS, SMALL, color::FG_2));
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(len(12.0))
        .min_h(len(36.0))
        .child(div().flex_1().min_w_0().child(words).children(why))
        .child(ways)
        .into_any_element()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::screens::shell::{Clock, ShellView};
    use crate::slots::SlotCx;
    use dilla_client::features::moderation::RemovalOutcome;
    use dilla_client::state::bot::{BotCatalogView, BotStatus, BotStatusState};
    use dilla_client::state::messages::ReasonEnd;
    use dilla_client::state::{
        Channel, ChannelGroupState, Community, CommunityId, MessageId, Timeline, TimelineItem,
        TimelineItemState, UserId,
    };
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use std::sync::Arc;

    const NOT_ALLOWED: &str = "You can\u{2019}t remove this message. Your role must be above the author\u{2019}s, and you need Manage messages in this channel.";
    const GONE: &str =
        "This message is already gone, or you can no longer see the channel. Nothing was removed.";
    const CLOCK: &str = "This device’s clock was ahead when you signed in, so it can’t remove messages yet. Nothing was removed. If the clock was an hour ahead, try again an hour after you signed in.";
    const OTHER: &str = "The server refused this. Nothing was removed. Try again.";
    const NO_LOG: &str = "This server keeps no moderation log, so neither your reason nor the message\u{2019}s words are kept.";
    /// No more: the host keeps the signed record of every moderator's removal.
    const NOTHING_KEPT: &str = "This server keeps no moderation log.";
    const UNKNOWN: &str = "Dilla could not confirm whether the message was removed. Check again with this same request; do not start another removal.";

    /// A shell on one channel, and the messages area's state.
    fn shell(cx: &mut TestAppContext) -> (SlotCx, Entity<MessageUi>, &mut VisualTestContext) {
        let (ctx, _, ui, vcx) = shell_of(cx, |_| {});
        (ctx, ui, vcx)
    }

    /// [`shell`], with what `change` adds to its state.
    pub(crate) fn shell_of(
        cx: &mut TestAppContext,
        change: impl FnOnce(&mut AppState),
    ) -> (
        SlotCx,
        Entity<ShellView>,
        Entity<MessageUi>,
        &mut VisualTestContext,
    ) {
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
        change(&mut s);
        let ctx = SlotCx {
            state: Arc::new(s),
            community: Some(CommunityId([1; 16])),
            channel: Some(ChannelId([2; 16])),
            ..SlotCx::default()
        };
        let state = ctx.state.clone();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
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
        (ctx, shell, ui, vcx)
    }

    /// Another person's message `n`.
    pub(crate) fn message(n: u8) -> TimelineItem {
        TimelineItem {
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
        }
    }

    /// Asks to remove [`message`] `n`.
    fn ask(ctx: &SlotCx, ui: &Entity<MessageUi>, n: u8, vcx: &mut VisualTestContext) {
        let item = message(n);
        vcx.update(|window, cx| {
            ui.update(cx, |ui, cx| ui.ask_moderate(ctx, &item, None, window, cx));
        });
        vcx.run_until_parked();
    }

    /// The person types `text` into the reason.
    pub(crate) fn type_reason(text: &str, vcx: &mut VisualTestContext) {
        let field = vcx.debug_bounds("moderation-reason").expect("the reason");
        vcx.simulate_click(field.center(), Modifiers::none());
        vcx.simulate_input(text);
        vcx.run_until_parked();
    }

    /// The attempt being sent is answered with `removal`.
    fn answer(ui: &Entity<MessageUi>, removal: Removal, vcx: &mut VisualTestContext) {
        let evidence = match removal {
            Removal::Accepted => Evidence::Accepted,
            _ => Evidence::Unknown,
        };
        answer_with(ui, removal, evidence, vcx);
    }

    pub(crate) fn answer_with(
        ui: &Entity<MessageUi>,
        removal: Removal,
        evidence: Evidence,
        vcx: &mut VisualTestContext,
    ) {
        vcx.update(|window, cx| {
            ui.update(cx, |ui, cx| {
                let m = ui.moderating.as_mut().expect("the dialog");
                m.wait(window, cx);
                let outcome = RemovalOutcome {
                    removal,
                    proof_request_id: [7; 16],
                    evidence_request_id: None,
                    evidence,
                };
                ui.removal_answered(outcome, window, cx);
                cx.notify();
            });
        });
        vcx.run_until_parked();
    }

    /// The nodes a screen reader is given in the frame now drawn: role, name and description.
    pub(crate) fn nodes(
        vcx: &mut VisualTestContext,
    ) -> Vec<(gpui::accesskit::Role, String, String)> {
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let tree = window.a11y_tree_update().expect("accessibility is on");
            let text = |t: Option<&str>| t.unwrap_or_default().to_owned();
            tree.nodes
                .iter()
                .map(|(_, n)| (n.role(), text(n.label()), text(n.description())))
                .collect()
        })
    }

    /// What a screen reader is alerted to.
    pub(crate) fn alerts(vcx: &mut VisualTestContext) -> Vec<String> {
        let alert = |(role, name, _)| (role == gpui::accesskit::Role::Alert).then_some(name);
        nodes(vcx).into_iter().filter_map(alert).collect()
    }

    pub(crate) fn says(vcx: &mut VisualTestContext) -> Vec<String> {
        nodes(vcx).into_iter().map(|(_, name, _)| name).collect()
    }

    #[track_caller]
    pub(crate) fn press(id: &'static str, vcx: &mut VisualTestContext) {
        let Some(at) = vcx.debug_bounds(id) else {
            panic!("no {id}");
        };
        vcx.simulate_click(at.center(), Modifiers::none());
        vcx.run_until_parked();
    }

    /// Which part of the dialog has the focus.
    pub(crate) fn focused(ui: &Entity<MessageUi>, vcx: &mut VisualTestContext) -> &'static str {
        vcx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let m = ui.read(cx).moderating.as_ref().expect("the dialog");
            let reason = m.reason.focus_handle(cx);
            [
                ("reason", &reason),
                ("note", &m.note),
                ("text", &m.text),
                ("cancel", &m.cancel),
                ("act", &m.act),
            ]
            .into_iter()
            .find_map(|(name, h)| h.is_focused(window).then_some(name))
            .unwrap_or("nothing")
        })
    }

    /// Nobody counts bytes: nothing is said while there is room, then about how many letters like the typed ones fit.
    #[gpui::test]
    fn the_reason_says_its_room_only_near_the_end(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        ask(&ctx, &ui, 3, vcx);
        assert_eq!(focused(&ui, vcx), "reason");
        // What stands over the field with `n` letters in it, the last of them typed, and what was read out last.
        let room = |letter: &str, n: usize, vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| {
                let reason = ui.read(cx).moderating.as_ref().unwrap().reason.clone();
                reason.update(cx, |r, cx| r.set_value(letter.repeat(n - 1), window, cx));
            });
            vcx.simulate_input(letter);
            vcx.run_until_parked();
            let said = says(vcx);
            assert!(said.iter().any(|s| s == "Reason, required"), "{said:?}");
            assert!(!said.iter().any(|s| s.contains("bytes")), "{said:?}");
            let of_the_room = |s: &String| s.starts_with("room for") || s.contains(" is full.");
            let read = vcx.update(|window, cx| {
                dilla_desktop_ui::a11y::last_announcement(window, cx).map(|s| s.to_string())
            });
            let over = said.into_iter().filter(of_the_room).collect::<Vec<_>>();
            (over.join(" | "), read.unwrap_or_default())
        };
        let about = |n: u32| format!("room for about {n} more characters");
        let full = "The reason is full.".to_owned();
        assert_eq!(room("x", 823, vcx), (String::new(), String::new()));
        assert_eq!(room("x", 824, vcx), (about(200), about(200)));
        // The count goes down in silence.
        assert_eq!(room("x", 900, vcx), (about(124), about(200)));
        // Two bytes for one letter.
        assert_eq!(room("\u{e5}", 450, vcx).0, about(62));
        assert_eq!(room("x", 1023, vcx).0, "room for one more character");
        // Three bytes for each, and one left: a plain letter still fits.
        assert_eq!(room("\u{20ac}", 341, vcx).0, "room for one more character");
        assert_eq!(room("x", 1024, vcx), (full.clone(), full.clone()));
        // Past it, that Remove went off is said, once.
        let shorten = t("shell.moderation.reason.shorten").to_owned();
        assert_eq!(room("x", 1025, vcx), (full.clone(), shorten.clone()));
        let read = |vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| dilla_desktop_ui::a11y::announcement_seq(window, cx))
        };
        let before = read(vcx);
        vcx.simulate_input("x");
        assert_eq!(read(vcx), before);
    }

    #[gpui::test]
    fn an_empty_reason_says_add_a_reason_and_removes_nothing(cx: &mut TestAppContext) {
        const WHY: &str = "Add a reason to remove.";
        let (ctx, ui, vcx) = shell(cx);
        ask(&ctx, &ui, 3, vcx);
        let sent = |vcx: &mut VisualTestContext| {
            ui.read_with(vcx, |ui, _| {
                ui.moderating.as_ref().unwrap().sent_reason.to_string()
            })
        };
        let why = |vcx: &mut VisualTestContext| {
            let mut nodes = nodes(vcx).into_iter();
            nodes.find(|(_, name, _)| name == "Remove").unwrap().2
        };
        assert_eq!(why(vcx), WHY);
        press("message-moderate-confirm", vcx);
        assert_eq!(sent(vcx), "");
        type_reason("  ", vcx);
        press("message-moderate-confirm", vcx);
        assert_eq!(sent(vcx), "", "spaces are no reason");
        type_reason("rude", vcx);
        assert_eq!(why(vcx), "");
        press("message-moderate-confirm", vcx);
        assert_eq!(sent(vcx), "  rude");
        vcx.update(|window, cx| {
            ui.update(cx, |ui, cx| {
                let m = ui.moderating.as_ref().unwrap();
                m.reason
                    .update(cx, |r, cx| r.set_value("x".repeat(1025), window, cx));
            });
        });
        vcx.run_until_parked();
        assert_eq!(
            why(vcx),
            "The reason is too long. Shorten it to remove the message."
        );
    }

    #[gpui::test]
    fn the_words_are_shown_here_only(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        ask(&ctx, &ui, 3, vcx);
        let said = says(vcx);
        for words in ["spam", "Shown here only."] {
            assert!(said.iter().any(|s| s == words), "{words}: {said:?}");
        }
        let kept = |s: &String| s.contains("The message\u{2019}s words are not kept.");
        assert!(said.iter().any(kept), "{said:?}");
    }

    /// The catalog of a server without a Bot.
    pub(crate) fn no_bot() -> BotCatalogView {
        BotCatalogView {
            revision: 1,
            commands: Vec::new(),
            status: BotStatus {
                state: BotStatusState::Absent,
                since: None,
            },
            bot_channels: None,
            bot_user: None,
            fingerprint: None,
        }
    }

    /// The 90 days are the Bot's: where no Bot takes cases, nobody promises them.
    #[gpui::test]
    fn the_log_is_promised_only_where_there_is_one(cx: &mut TestAppContext) {
        const LOG: &str = "Kept in the moderation log for 90 days, for people with View audit log. The message\u{2019}s words are not kept.";
        for (bot, said, not) in [(true, LOG, NOTHING_KEPT), (false, NOTHING_KEPT, LOG)] {
            let (ctx, _, ui, vcx) = shell_of(cx, |s| {
                if !bot {
                    s.bot.catalogs.insert(CommunityId([1; 16]), no_bot());
                }
            });
            ask(&ctx, &ui, 3, vcx);
            let says = says(vcx);
            assert!(says.iter().any(|s| s == said), "{bot}: {says:?}");
            assert!(!says.iter().any(|s| s == not), "{bot}: {says:?}");
            // Where nothing keeps a reason, none is asked for.
            let asks = vcx.debug_bounds("moderation-reason").is_some();
            assert_eq!(asks, bot);
            assert_eq!(focused(&ui, vcx), if bot { "reason" } else { "cancel" });
            let why = nodes(vcx).into_iter().find(|(_, name, _)| name == "Remove");
            assert_eq!(why.unwrap().2.is_empty(), !bot);
            if bot {
                type_reason("rude", vcx);
            }
            // A Bot comes, or goes, after the drawing, and Remove is pressed before the next: what was said goes with the
            // request.
            let sent = vcx.update(|window, cx| {
                ui.update(cx, |ui, cx| {
                    let ctx = ui.ctx.as_mut().unwrap();
                    let mut state = (*ctx.state).clone();
                    state.bot.catalogs.clear();
                    if bot {
                        state.bot.catalogs.insert(CommunityId([1; 16]), no_bot());
                    }
                    ctx.state = Arc::new(state);
                    ui.remove_for_everyone(window, cx);
                    ui.moderating.as_ref().and_then(|m| m.sent_logged)
                })
            });
            assert_eq!(sent, Some(bot));
        }
    }

    const EDITED: &str = "see you all at the raid";

    /// [`asked_over_a_log`], with the answer that the message was edited meanwhile.
    fn edited_meanwhile(
        cx: &mut TestAppContext,
    ) -> (
        SlotCx,
        Entity<ShellView>,
        Entity<MessageUi>,
        &mut VisualTestContext,
    ) {
        let (ctx, shell, ui, vcx) = asked_over_a_log(cx);
        answer(&ui, Removal::Rejected(Refusal::Changed), vcx);
        (ctx, shell, ui, vcx)
    }

    /// [`shell_of`] with message 3 in its log, asked about, with a reason.
    fn asked_over_a_log(
        cx: &mut TestAppContext,
    ) -> (
        SlotCx,
        Entity<ShellView>,
        Entity<MessageUi>,
        &mut VisualTestContext,
    ) {
        let (ctx, shell, ui, vcx) = shell_of(cx, |s| {
            let log = Timeline {
                channel_id: ChannelId([2; 16]),
                group: ChannelGroupState::Active,
                items: vec![message(3)],
                has_earlier: false,
            };
            s.timelines.insert(log.channel_id, log);
        });
        ask(&ctx, &ui, 3, vcx);
        type_reason("rude", vcx);
        (ctx, shell, ui, vcx)
    }

    /// The app's log shows message 3 as `change` leaves it.
    pub(crate) fn publish(
        (ctx, shell): (&SlotCx, &Entity<ShellView>),
        change: impl FnOnce(&mut TimelineItem),
        vcx: &mut VisualTestContext,
    ) {
        let mut state = (*ctx.state).clone();
        let log = state.timelines.get_mut(&ChannelId([2; 16])).unwrap();
        change(&mut log.items[0]);
        shell.update(vcx, |s, cx| s.set_state(Arc::new(state), cx));
        vcx.run_until_parked();
    }

    /// As in the report dialog: nothing is removed, and the dialog asks anew over the text as it reads now.
    #[gpui::test]
    fn an_edit_while_the_dialog_is_open_asks_anew(cx: &mut TestAppContext) {
        let (ctx, shell, ui, vcx) = edited_meanwhile(cx);
        let said = |words: &str, vcx: &mut VisualTestContext| says(vcx).iter().any(|s| s == words);
        assert!(said(t("shell.moderation.changed.waiting"), vcx));
        assert_eq!(
            focused(&ui, vcx),
            "cancel",
            "Enter does not go on by itself"
        );
        // Nothing goes out before the new text is on show.
        press("message-moderate-confirm", vcx);
        ui.read_with(vcx, |ui, _| {
            let m = ui.moderating.as_ref().unwrap();
            assert_eq!(m.sent_reason.as_str(), "", "the press did nothing");
        });
        publish((&ctx, &shell), |i| i.body = EDITED.into(), vcx);
        assert_eq!(alerts(vcx), [t("shell.moderation.changed")]);
        assert_eq!(focused(&ui, vcx), "note", "not on Remove");
        assert!(said(EDITED, vcx) && !said("spam", vcx), "{:?}", says(vcx));
        assert!(!said("Shown here only.", vcx), "the note holds the words");
        let version = "Remove takes this version away from #general for everyone. Copies someone already saved stay with them. This cannot be undone.";
        assert!(said(version, vcx), "{:?}", says(vcx));
        assert_eq!(reason(&ui, vcx), "rude");
        press("message-moderate-confirm", vcx);
        ui.read_with(vcx, |ui, _| {
            let m = ui.moderating.as_ref().unwrap();
            assert_eq!(m.sent_reason.as_str(), "rude", "now it goes out");
        });
    }

    /// Somebody who went back to the reason while the new text was on its way goes on typing there.
    #[gpui::test]
    fn the_new_text_leaves_the_focus_in_the_reason(cx: &mut TestAppContext) {
        let (ctx, shell, ui, vcx) = edited_meanwhile(cx);
        vcx.update(|window, cx| {
            let reason = ui.read(cx).moderating.as_ref().unwrap().reason.clone();
            reason.focus_handle(cx).focus(window, cx);
        });
        publish((&ctx, &shell), |i| i.body = EDITED.into(), vcx);
        assert_eq!(alerts(vcx), [t("shell.moderation.changed")]);
        assert_eq!(focused(&ui, vcx), "reason");
    }

    /// The author deleted it before the new text came: the dialog says so, and shows its words no longer.
    #[gpui::test]
    fn a_removal_while_the_dialog_is_open_takes_the_words_away(cx: &mut TestAppContext) {
        let (ctx, shell, ui, vcx) = edited_meanwhile(cx);
        assert!(says(vcx).iter().any(|s| s == "spam"));
        let gone = |i: &mut TimelineItem| {
            i.state = TimelineItemState::Deleted;
            i.body.clear();
        };
        publish((&ctx, &shell), gone, vcx);
        assert!(alerts(vcx).is_empty(), "it is no failure");
        assert!(says(vcx).iter().any(|s| s == GONE));
        assert!(!says(vcx).iter().any(|s| s == "spam"), "{:?}", says(vcx));
        // The host's answer says the same.
        ask(&ctx, &ui, 3, vcx);
        answer(&ui, Removal::Rejected(Refusal::Gone), vcx);
        only_closes(&ui, vcx);
    }

    /// The dialog says that the message is gone, and there is nothing to do in it but close it.
    fn only_closes(ui: &Entity<MessageUi>, vcx: &mut VisualTestContext) {
        assert!(alerts(vcx).is_empty());
        let said = says(vcx);
        let has = |words: &str| said.iter().any(|s| s == words);
        assert!(
            has(GONE) && has("Nothing was removed") && has("Close"),
            "{said:?}"
        );
        assert!(!has("spam") && !has("Remove") && !has("Cancel"), "{said:?}");
        assert!(vcx.debug_bounds("moderation-reason").is_none());
        assert_eq!(focused(ui, vcx), "act");
        press("message-moderate-confirm", vcx);
        assert!(ui.read_with(vcx, |ui, _| ui.moderating.is_none()));
    }

    /// The edit is in the log before the answer is here: the dialog shows it at once, and asks nobody to wait.
    #[gpui::test]
    fn an_edit_that_is_here_already_shows_with_the_answer(cx: &mut TestAppContext) {
        let (ctx, shell, ui, vcx) = asked_over_a_log(cx);
        publish((&ctx, &shell), |i| i.body = EDITED.into(), vcx);
        vcx.update(|window, cx| {
            ui.update(cx, |ui, cx| {
                let m = ui.moderating.as_mut().expect("the dialog");
                m.wait(window, cx);
                let changed = Removal::Rejected(Refusal::Changed);
                let outcome = RemovalOutcome {
                    removal: changed,
                    proof_request_id: [7; 16],
                    evidence_request_id: None,
                    evidence: Evidence::Unknown,
                };
                ui.removal_answered(outcome, window, cx);
                let edited = ui.moderating.as_ref().map(|m| m.edited);
                assert_eq!(edited, Some(Edited::Shown), "before the next frame");
            });
        });
        assert!(says(vcx).iter().any(|s| s == EDITED));
    }

    /// Nobody has to press Remove first: the words leave as soon as the app knows that the message is gone.
    #[gpui::test]
    fn a_message_that_goes_while_the_dialog_asks_leaves_it(cx: &mut TestAppContext) {
        let (ctx, shell, ui, vcx) = asked_over_a_log(cx);
        publish((&ctx, &shell), |i| i.body = EDITED.into(), vcx);
        assert!(says(vcx).iter().any(|s| s == "spam"), "an edit waits");
        let gone = |i: &mut TimelineItem| i.state = TimelineItemState::Deleted;
        publish((&ctx, &shell), gone, vcx);
        only_closes(&ui, vcx);
    }

    /// [`publish`] of what the client says of files that stay.
    fn publish_kept(
        (ctx, shell): (&SlotCx, &Entity<ShellView>),
        kept: Vec<KeptFiles>,
        vcx: &mut VisualTestContext,
    ) {
        let mut state = (*ctx.state).clone();
        state.messages.files_kept = kept;
        shell.update(vcx, |s, cx| s.set_state(Arc::new(state), cx));
        vcx.run_until_parked();
    }

    fn kept(channel: u8, seq: u64, shown_elsewhere: bool, anothers: bool) -> KeptFiles {
        let channel = ChannelId([channel; 16]);
        KeptFiles {
            channel,
            seq,
            shown_elsewhere,
            anothers,
        }
    }

    const HELD: &str = "One of its files stays for now: another message in this channel still shows it. It goes when that message is removed too.";
    const ANOTHERS: &str =
        "One of its files was uploaded by somebody else, so that file stays on the host.";
    const HELD_LATER: &str = "A file of a message you removed stays on the host until another message in this channel, which still shows it, is removed too.";
    const ANOTHERS_LATER: &str =
        "A file of a message you removed stays on the host, because somebody else uploaded it.";

    /// Never silence: the end of the dialog says that a file stayed, whether that is known before the end or after it.
    #[gpui::test]
    fn the_end_says_that_a_file_stays(cx: &mut TestAppContext) {
        let (ctx, shell, ui, vcx) = asked_over_a_log(cx);
        let said = |vcx: &mut VisualTestContext| {
            let said = says(vcx);
            [HELD, ANOTHERS, HELD_LATER, ANOTHERS_LATER].map(|w| said.iter().any(|s| s == w))
        };
        publish_kept((&ctx, &shell), vec![kept(2, 3, true, false)], vcx);
        assert_eq!(said(vcx), [false; 4], "it is not removed yet");
        answer(&ui, Removal::Accepted, vcx);
        assert_eq!(said(vcx), [true, false, false, false]);
        publish_kept((&ctx, &shell), vec![kept(2, 3, true, true)], vcx);
        assert_eq!(said(vcx), [true, true, false, false]);
        assert_eq!(focused(&ui, vcx), "act");
        press("message-moderate-confirm", vcx);
        assert_eq!(said(vcx), [false; 4], "told");
    }

    /// The answer came before its reason was dealt with: the dialog follows that by itself.
    #[gpui::test]
    fn the_end_follows_the_reason(cx: &mut TestAppContext) {
        let (ctx, shell, ui, vcx) = asked_over_a_log(cx);
        let proof = |n: u8, evidence| ReasonEnd {
            proof: [n; 16],
            evidence,
        };
        let publish = |reasons: Vec<ReasonEnd>, vcx: &mut VisualTestContext| {
            let mut state = (*ctx.state).clone();
            state.messages.reasons = reasons;
            shell.update(vcx, |s, cx| s.set_state(Arc::new(state), cx));
            vcx.run_until_parked();
        };
        answer_with(&ui, Removal::Accepted, Evidence::Pending, vcx);
        let said = |key: &str, vcx: &mut VisualTestContext| says(vcx).iter().any(|s| s == t(key));
        assert!(said("shell.moderation.evidencePending", vcx));
        publish(vec![proof(9, Evidence::Accepted)], vcx);
        assert!(said("shell.moderation.evidencePending", vcx), "another's");
        let own = ui.read_with(vcx, |ui, _| {
            ui.moderating.as_ref().unwrap().proof.unwrap()[0]
        });
        publish(vec![proof(own, Evidence::Accepted)], vcx);
        assert!(said("shell.moderation.evidenceSent", vcx));
        assert_eq!(focused(&ui, vcx), "act");
    }

    /// The instance took the removal: that is said at once, Done is there, and the reason has its own line, which changes
    /// without the rest.
    #[gpui::test]
    fn the_removal_is_said_before_its_reason_arrived(cx: &mut TestAppContext) {
        let (_, _, ui, vcx) = asked_over_a_log(cx);
        accept(&ui, vcx);
        let said = says(vcx);
        let has = |words: &str| said.iter().any(|s| s == words);
        assert!(has("Message removed.") && has("Done"), "{said:?}");
        assert!(has("Sending your reason to the moderation log\u{2026}"));
        assert_eq!(focused(&ui, vcx), "act");
        let at = vcx.debug_bounds("message-moderate-confirm");
        answer_late(&ui, Evidence::Accepted, vcx);
        let said = says(vcx);
        let has = |words: &str| said.iter().any(|s| s == words);
        assert!(has("Message removed.") && has("Your reason is in the moderation log."));
        assert_eq!(focused(&ui, vcx), "act");
        assert_eq!(
            vcx.debug_bounds("message-moderate-confirm"),
            at,
            "nothing moves"
        );
    }

    /// Closed while the reason was on its way: nothing more is said when it arrives, and the line under the log offers to
    /// send it again when it did not.
    #[gpui::test]
    fn a_reason_on_its_way_needs_nobody_to_wait(cx: &mut TestAppContext) {
        for evidence in [Evidence::Accepted, Evidence::Unknown] {
            let (ctx, _, ui, vcx) = asked_over_a_log(cx);
            accept(&ui, vcx);
            press("message-moderate-confirm", vcx);
            let quiet = |vcx: &mut VisualTestContext| {
                let said = says(vcx);
                !said
                    .iter()
                    .any(|s| s.starts_with("Message removed") || s.contains("Try again"))
            };
            assert!(quiet(vcx), "{:?}", says(vcx));
            answer_late(&ui, evidence, vcx);
            if evidence == Evidence::Accepted {
                assert!(quiet(vcx), "{:?}", says(vcx));
                assert!(ui.read_with(vcx, |ui, _| ui.moderating.is_none()));
                continue;
            }
            // It may be there: "did not reach" would not be true.
            let name = named(&ctx);
            assert_eq!(statuses(vcx), [unsure(&ctx)]);
            let ways = ["Try again", "Dismiss"].map(|w| format!("{w}, {name}"));
            assert_eq!(goes_on(vcx), ways);
            // Its answer is not that of the next dialog, also of the same message.
            accept_none(&ctx, &ui, vcx);
        }
    }

    const DOUBT: &str = "Dilla does not know whether it arrived";

    /// The box with one row, in doubt.
    fn unsure(ctx: &SlotCx) -> String {
        let head = "Your reason for 1 removal is not confirmed in the moderation log.";
        format!("{head} {} \u{b7} {DOUBT}", named(ctx))
    }

    /// What names a message of these tests once it is removed, in the zone the tests run in.
    fn named(ctx: &SlotCx) -> String {
        let clock = ctx.clock;
        let time = crate::format::time_in(message(3).ts, &|secs| clock.offset(secs));
        format!("06060606\u{2019}s message from {time}")
    }

    /// What the box under the log is read as.
    fn statuses(vcx: &mut VisualTestContext) -> Vec<String> {
        let all = nodes(vcx)
            .into_iter()
            .filter(|(role, _, _)| *role == Role::Status);
        let of_the_box = |s: &String| s.contains("did not reach") || s.starts_with("Your reason");
        all.map(|(_, name, _)| name).filter(of_the_box).collect()
    }

    /// The names of its buttons.
    fn goes_on(vcx: &mut VisualTestContext) -> Vec<String> {
        let named = |s: &String| s.contains(", ") && s.contains("\u{2019}s message from ");
        let buttons = nodes(vcx)
            .into_iter()
            .filter(|(role, _, _)| *role == Role::Button);
        buttons.map(|(_, name, _)| name).filter(named).collect()
    }

    /// Message `n` is removed with a reason, its dialog closed, and then the reason ends as `evidence`.
    fn removed(
        (ctx, ui): (&SlotCx, &Entity<MessageUi>),
        n: u8,
        evidence: Evidence,
        vcx: &mut VisualTestContext,
    ) {
        ask(ctx, ui, n, vcx);
        type_reason("rude", vcx);
        accept(ui, vcx);
        press("message-moderate-confirm", vcx);
        answer_late(ui, evidence, vcx);
    }

    /// Whether the first button of the box's row `n` has the focus.
    fn on_row(n: usize, vcx: &mut VisualTestContext) -> bool {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let ui = super::super::ui::handle(window, cx).expect("the messages");
            let ui = ui.read(cx);
            let mut rows: Vec<_> = (ui.earlier.iter().chain(&ui.moderating))
                .filter(|m| m.reason_missing())
                .collect();
            rows.sort_by_key(|m| m.seq);
            rows.get(n).is_some_and(|m| m.act.is_focused(window))
        })
    }

    /// O5: one box, one row for each message, named by its author and its time, with its own way to go on.
    #[gpui::test]
    fn reasons_that_did_not_arrive_have_a_row_each(cx: &mut TestAppContext) {
        let (ctx, _, ui, vcx) = shell_of(cx, |_| {});
        let of = (&ctx, &ui);
        removed(of, 3, Evidence::Pending, vcx);
        let name = named(&ctx);
        let one = format!("{name} was removed, but your reason did not reach the moderation log.");
        assert_eq!(statuses(vcx), [one.as_str()]);
        assert_eq!(goes_on(vcx), [format!("Try again, {name}")]);
        removed(of, 4, Evidence::Rejected, vcx);
        removed(of, 5, Evidence::NoBot, vcx);
        let head = "3 removals: your reasons did not reach the moderation log.";
        let said = statuses(vcx);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with(head), "{said:?}");
        assert_eq!(said[0].matches(name.as_str()).count(), 3);
        // Where nothing is left to try, the row says why and has Done.
        let ways: Vec<_> = (goes_on(vcx).iter())
            .map(|s| s.split(',').next().unwrap().to_owned())
            .collect();
        assert_eq!(ways, ["Try again", "Done", "Done"]);
        // Done takes its own row only, and the next has the focus.
        press("moderation-reason-action-1", vcx);
        assert!(on_row(1, vcx));
        assert_eq!(goes_on(vcx).len(), 2);
        press("moderation-reason-action-1", vcx);
        assert_eq!(statuses(vcx), [one.as_str()]);
        assert!(ui.read_with(vcx, |ui, _| {
            ui.earlier.len() + usize::from(ui.moderating.is_some()) == 1
        }));
        // One whose end is not known does not say that it did not arrive.
        removed(of, 6, Evidence::Unknown, vcx);
        let said = statuses(vcx);
        let head = "Your reasons for 2 removals are not confirmed in the moderation log.";
        let both = format!("{head} {name} \u{b7} did not arrive, {name} \u{b7} {DOUBT}");
        assert_eq!(said, [both]);
        assert!(!says(vcx).iter().any(|s| s.starts_with("Message removed.")));
    }

    /// The reason may be in the log, and only an answer that it is ends that: the Bot being away, a refusal or a log that is
    /// gone since does not make it one that did not arrive.
    #[gpui::test]
    fn a_lost_answer_stays_in_doubt(cx: &mut TestAppContext) {
        let (ctx, _, ui, vcx) = shell_of(cx, |_| {});
        removed((&ctx, &ui), 3, Evidence::Unknown, vcx);
        let unsure = [unsure(&ctx)];
        assert_eq!(statuses(vcx), unsure);
        for evidence in [Evidence::Pending, Evidence::Rejected, Evidence::NoBot] {
            answer_late(&ui, evidence, vcx);
            assert_eq!(statuses(vcx), unsure, "{evidence:?}");
            assert_eq!(goes_on(vcx).len(), 2, "Try again and Dismiss");
        }
        // Sent again by itself, or by the person: it is there.
        answer_late(&ui, Evidence::Accepted, vcx);
        assert_eq!(statuses(vcx).len(), 0);
        let there = "Message removed. Your reason is in the moderation log.";
        assert!(says(vcx).iter().any(|s| s == there), "{:?}", says(vcx));
        // What was only owed did not arrive, and one that is refused then has no way on.
        press("moderation-status-action", vcx);
        removed((&ctx, &ui), 4, Evidence::Pending, vcx);
        assert!(statuses(vcx)[0].contains("did not reach"));
        answer_late(&ui, Evidence::Rejected, vcx);
        assert_eq!(goes_on(vcx), [format!("Done, {}", named(&ctx))]);
    }

    /// A row in doubt can be put away at once: "Dismiss" takes its line only, and the reason is still owed.
    #[gpui::test]
    fn a_doubt_can_be_dismissed(cx: &mut TestAppContext) {
        let (ctx, _, ui, vcx) = shell_of(cx, |_| {});
        removed((&ctx, &ui), 3, Evidence::Unknown, vcx);
        removed((&ctx, &ui), 4, Evidence::Pending, vcx);
        // The messages' rows, where a dialog gives the focus back to.
        let row = vcx.update(|_, cx| cx.focus_handle());
        ui.update(vcx, |ui, _| {
            for m in ui.earlier.iter_mut().chain(&mut ui.moderating) {
                m.set_back(row.clone());
            }
        });
        let name = named(&ctx);
        let (again, dismiss) = (format!("Try again, {name}"), format!("Dismiss, {name}"));
        assert_eq!(goes_on(vcx), [again.as_str(), &dismiss, &again]);
        let only = "Dismiss puts only that line away. The removal itself stands either way.";
        assert!(says(vcx).iter().any(|s| s == only));
        press("moderation-reason-dismiss-0", vcx);
        assert!(on_row(0, vcx), "the next row");
        assert_eq!(goes_on(vcx), [again]);
        assert!(statuses(vcx)[0].contains("did not reach"));
        assert!(!says(vcx).iter().any(|s| s == only));
        // From the last row to the log.
        ui.update(vcx, |ui, cx| {
            for m in ui.earlier.iter_mut().chain(&mut ui.moderating) {
                m.evidence = Some(Evidence::Unknown);
            }
            cx.notify();
        });
        vcx.run_until_parked();
        press("moderation-reason-dismiss-0", vcx);
        assert_eq!(statuses(vcx).len(), 0);
        let log = ui.read_with(vcx, |ui, _| ui.log_focus.clone().expect("a log"));
        assert!(vcx.update(|window, _| log.is_focused(window)));
    }

    /// A file is named by its message, never by its own name; several of one message have one row, and what is pressed there is
    /// done for each.
    #[gpui::test]
    fn the_reason_of_a_file_has_a_row(cx: &mut TestAppContext) {
        let (ctx, _, ui, vcx) = shell_of(cx, |_| {});
        let mut item = message(3);
        let file = |index| dilla_client::state::messages::Attachment {
            index,
            size: 9,
            mime: "text/plain".into(),
            name: "loot-list.txt".into(),
            state: dilla_client::state::messages::FileState::Present,
        };
        item.attachments = (0..3).map(file).collect();
        let remove = |index: u32, evidence, vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| {
                let button = cx.focus_handle();
                ui.update(cx, |ui, cx| {
                    ui.ask_remove_file(&ctx, &item, index, (None, button), window, cx);
                });
            });
            vcx.run_until_parked();
            type_reason("an address", vcx);
            accept(&ui, vcx);
            press("message-moderate-confirm", vcx);
            answer_late(&ui, evidence, vcx);
        };
        let name = named(&ctx);
        remove(0, Evidence::Pending, vcx);
        let one = format!(
            "A file in {name} was removed, but your reason did not reach the moderation log."
        );
        assert_eq!(statuses(vcx), [one]);
        assert_eq!(goes_on(vcx), [format!("Try again, A file in {name}")]);
        remove(1, Evidence::Pending, vcx);
        let two =
            format!("2 removals: your reasons did not reach the moderation log. 2 files in {name}");
        assert_eq!(statuses(vcx), [two]);
        assert_eq!(goes_on(vcx), [format!("Try again, 2 files in {name}")]);
        // One in doubt is not one of those that did not arrive.
        remove(2, Evidence::Unknown, vcx);
        let three = format!(
            "Your reasons for 3 removals are not confirmed in the moderation log. 2 files in {name} \u{b7} did not arrive, A file in {name} \u{b7} {DOUBT}"
        );
        assert_eq!(statuses(vcx), [three]);
        assert!(!says(vcx).iter().any(|s| s.contains("loot-list")));
        press("moderation-reason-dismiss-1", vcx);
        assert_eq!(goes_on(vcx), [format!("Try again, 2 files in {name}")]);
        // Refused for good: Done takes the row, and with it both.
        ui.update(vcx, |ui, cx| {
            for m in ui.earlier.iter_mut().chain(&mut ui.moderating) {
                m.evidence = Some(Evidence::Rejected);
            }
            cx.notify();
        });
        vcx.run_until_parked();
        assert_eq!(goes_on(vcx), [format!("Done, 2 files in {name}")]);
        press("moderation-reason-action-0", vcx);
        assert_eq!(statuses(vcx).len(), 0);
        assert!(ui.read_with(vcx, |ui, _| ui.earlier.is_empty()
            && ui.moderating.is_none()));
    }

    /// The app sends owed reasons again by itself. Without an answer to that, the log may have one that was told as missing;
    /// what is said while the person tries again waits for their own answer.
    #[gpui::test]
    fn a_lost_answer_of_the_app_itself_is_heard(cx: &mut TestAppContext) {
        let (ctx, shell, ui, vcx) = shell_of(cx, |_| {});
        removed((&ctx, &ui), 3, Evidence::Pending, vcx);
        assert!(statuses(vcx)[0].contains("did not reach"));
        let publish = |evidence, vcx: &mut VisualTestContext| {
            let mut state = (*ctx.state).clone();
            let proof = [7; 16];
            state.messages.reasons = vec![ReasonEnd { proof, evidence }];
            shell.update(vcx, |s, cx| s.set_state(Arc::new(state), cx));
            vcx.run_until_parked();
        };
        publish(Evidence::Unknown, vcx);
        let unsure = [unsure(&ctx)];
        assert_eq!(statuses(vcx), unsure);
        // Tried again: the old news is not the answer.
        ui.update(vcx, |ui, cx| {
            ui.moderating.as_mut().unwrap().evidence = None;
            cx.notify();
        });
        vcx.run_until_parked();
        assert_eq!(statuses(vcx).len(), 0);
        publish(Evidence::Unknown, vcx);
        assert_eq!(statuses(vcx).len(), 0);
        answer_late(&ui, Evidence::Pending, vcx);
        assert_eq!(statuses(vcx), unsure);
    }

    /// A row that has the focus and goes by itself gives it to the next, the last one to the log.
    #[gpui::test]
    fn the_focus_outlives_its_row(cx: &mut TestAppContext) {
        let (ctx, shell, ui, vcx) = shell_of(cx, |_| {});
        for n in 3..6 {
            removed((&ctx, &ui), n, Evidence::Pending, vcx);
        }
        // Each has a proof of its own here.
        let handles = ui.update(vcx, |ui, _| {
            let ui = &mut *ui;
            let mut all: Vec<_> = ui.earlier.iter_mut().chain(&mut ui.moderating).collect();
            for (n, m) in all.iter_mut().enumerate() {
                m.proof = Some([n as u8 + 1; 16]);
            }
            all.iter().map(|m| m.act.clone()).collect::<Vec<_>>()
        });
        vcx.update(|window, cx| handles[1].focus(window, cx));
        vcx.run_until_parked();
        let stored = |of: &[u8], vcx: &mut VisualTestContext| {
            let mut state = (*ctx.state).clone();
            state.messages.reasons = (of.iter())
                .map(|n| ReasonEnd {
                    proof: [*n; 16],
                    evidence: Evidence::Accepted,
                })
                .collect();
            shell.update(vcx, |s, cx| s.set_state(Arc::new(state), cx));
            vcx.run_until_parked();
        };
        let on = |h: &gpui::FocusHandle, vcx: &mut VisualTestContext| {
            vcx.update(|window, _| h.is_focused(window))
        };
        stored(&[1], vcx);
        assert!(on(&handles[1], vcx), "another's row went");
        stored(&[1, 2], vcx);
        assert!(on(&handles[2], vcx), "the next row");
        stored(&[1, 2, 3], vcx);
        let log = ui.read_with(vcx, |ui, _| ui.log_focus.clone().expect("a log"));
        assert!(on(&log, vcx), "the log");
    }

    /// A new message is read out and then leaves the live region: removed since, its words would still be there for a reader's
    /// cursor.
    #[gpui::test]
    fn a_message_read_out_does_not_stay_behind(cx: &mut TestAppContext) {
        use dilla_desktop_ui::a11y::{READ_ONCE_MS, last_announcement};
        let (ctx, shell, _, vcx) = shell_of(cx, |_| {});
        let mut new = message(9);
        new.body = "nobody asked you".into();
        for items in [vec![message(3)], vec![message(3), new]] {
            let mut state = (*ctx.state).clone();
            let channel_id = ctx.channel.expect("a channel");
            let log = dilla_client::state::messages::Timeline {
                channel_id,
                group: dilla_client::state::ChannelGroupState::Active,
                items,
                has_earlier: false,
            };
            state.timelines.insert(channel_id, log);
            shell.update(vcx, |s, cx| s.set_state(Arc::new(state), cx));
            vcx.run_until_parked();
        }
        let heard = |vcx: &mut VisualTestContext| {
            let said = vcx.update(|window, cx| last_announcement(window, cx));
            said.is_some_and(|s| s.contains("nobody asked you"))
        };
        assert!(heard(vcx));
        let long = std::time::Duration::from_millis(READ_ONCE_MS + 100);
        vcx.executor().advance_clock(long);
        vcx.run_until_parked();
        assert!(!heard(vcx));
    }

    /// Twelve removals while the Bot is away: the log keeps its room, the heading stays, and Tab brings each row in sight.
    #[gpui::test]
    fn many_reasons_scroll_in_their_box(cx: &mut TestAppContext) {
        let (ctx, _, ui, vcx) = shell_of(cx, |_| {});
        for n in 3..15 {
            removed((&ctx, &ui), n, Evidence::Pending, vcx);
        }
        assert_eq!(goes_on(vcx).len(), 12);
        let list = vcx.debug_bounds("moderation-reasons-rows").expect("rows");
        assert!(list.size.height <= gpui::Pixels::from(170.0), "{list:?}");
        let first = ui.read_with(vcx, |ui, _| ui.earlier[0].act.clone());
        vcx.update(|window, cx| first.focus(window, cx));
        for n in 0..12 {
            // Only what the app draws by itself.
            vcx.run_until_parked();
            let id = super::super::id_of("moderation-reason-action", n);
            let at = vcx.debug_bounds(id).expect("its button");
            let shown = at.top() >= list.top() && at.bottom() <= list.bottom();
            assert!(shown, "{n}: {at:?} in {list:?}");
            let focused = vcx.update(|window, cx| {
                let ui = ui.read(cx);
                let mut all = ui.earlier.iter().chain(&ui.moderating);
                all.position(|m| m.act.is_focused(window))
            });
            assert_eq!(focused, Some(n));
            vcx.simulate_keystrokes("tab");
        }
    }

    /// The next message is asked about while the reason of the last is on its way: its row comes behind the next dialog,
    /// which stays as it is. A reason that is in the log has none.
    #[gpui::test]
    fn a_refused_reason_is_told_behind_the_next_removal(cx: &mut TestAppContext) {
        for evidence in [Evidence::Rejected, Evidence::Accepted] {
            let (ctx, _, ui, vcx) = asked_over_a_log(cx);
            accept(&ui, vcx);
            press("message-moderate-confirm", vcx);
            let first = ui.read_with(vcx, |ui, _| ui.moderating.as_ref().unwrap().id());
            ask(&ctx, &ui, 4, vcx);
            type_reason("rude", vcx);
            assert_eq!(statuses(vcx).len(), 0, "it is on its way");
            vcx.update(|_, cx| {
                let outcome = RemovalOutcome {
                    removal: Removal::Accepted,
                    proof_request_id: [7; 16],
                    evidence_request_id: None,
                    evidence,
                };
                ui.update(cx, |ui, cx| {
                    assert!(ui.earlier_answered(first, Some(&outcome), cx))
                });
            });
            vcx.run_until_parked();
            let kept = ui.read_with(vcx, |ui, _| ui.earlier.len());
            let told = usize::from(evidence == Evidence::Rejected);
            assert_eq!((statuses(vcx).len(), kept), (told, told));
            assert_eq!(reason(&ui, vcx), "rude", "the next dialog stays as it is");
        }
    }

    /// The Bot refuses the reason while Activity is open, which draws no log: back in the channel, the box says so.
    #[gpui::test]
    fn a_visit_to_activity_keeps_the_answer(cx: &mut TestAppContext) {
        let (_, shell, ui, vcx) = asked_over_a_log(cx);
        accept(&ui, vcx);
        press("message-moderate-confirm", vcx);
        shell.update(vcx, |s, cx| s.navigate(crate::router::Route::Activity, cx));
        vcx.run_until_parked();
        answer_late(&ui, Evidence::Rejected, vcx);
        shell.update(vcx, |s, cx| s.select(ChannelId([2; 16]), cx));
        vcx.run_until_parked();
        assert_eq!(statuses(vcx).len(), 1, "{:?}", says(vcx));
        press("moderation-reason-action-0", vcx);
        assert_eq!(statuses(vcx).len(), 0);
    }

    /// O6: nobody was asked for a reason, and the end was not known. No sentence speaks of one, in the dialog or under the
    /// log.
    #[gpui::test]
    fn a_removal_without_a_reason_never_mentions_one(cx: &mut TestAppContext) {
        let (ctx, _, ui, vcx) = shell_of(cx, |s| {
            s.bot.catalogs.insert(CommunityId([1; 16]), no_bot());
        });
        let no_reason = |vcx: &mut VisualTestContext| {
            let said = says(vcx);
            assert!(!said.iter().any(|s| s.contains("reason")), "{said:?}");
        };
        ask(&ctx, &ui, 3, vcx);
        no_reason(vcx);
        answer_with(&ui, Removal::Unknown, Evidence::Unknown, vcx);
        const ASK: &str = "Dilla could not confirm whether the message was removed. Check again with this same request; do not start another removal.";
        assert!(says(vcx).iter().any(|s| s == "Not confirmed yet"));
        assert!(alerts(vcx).iter().any(|s| s == ASK), "{:?}", alerts(vcx));
        assert_eq!(focused(&ui, vcx), "act");
        no_reason(vcx);
        // Closed on it: the line says it, and nothing names a reason that did not arrive.
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(says(vcx).iter().any(|s| s == ASK));
        no_reason(vcx);
        answer_with(&ui, Removal::Accepted, Evidence::NoBot, vcx);
        assert!(
            says(vcx)
                .iter()
                .any(|s| s == &format!("Message removed. {NOTHING_KEPT}") || s == NOTHING_KEPT),
            "{:?}",
            says(vcx)
        );
        no_reason(vcx);
    }

    /// The dialog of the same message anew: what an earlier one is told changes nothing in it.
    fn accept_none(ctx: &SlotCx, ui: &Entity<MessageUi>, vcx: &mut VisualTestContext) {
        let earlier = ui.read_with(vcx, |ui, _| ui.moderating.as_ref().unwrap().id());
        ask(ctx, ui, 3, vcx);
        type_reason("rude", vcx);
        vcx.update(|window, cx| {
            ui.update(cx, |ui, cx| {
                ui.moderating.as_mut().unwrap().wait(window, cx);
                ui.removal_accepted(earlier, [7; 16], window, cx);
                assert_eq!(ui.moderating.as_ref().unwrap().phase, ModPhase::Sending);
            });
        });
    }

    /// The attempt being sent was taken by the instance.
    fn accept(ui: &Entity<MessageUi>, vcx: &mut VisualTestContext) {
        vcx.update(|window, cx| {
            ui.update(cx, |ui, cx| {
                let m = ui.moderating.as_mut().expect("the dialog");
                m.wait(window, cx);
                let of = m.id();
                ui.removal_accepted(of, [7; 16], window, cx);
            });
        });
        vcx.run_until_parked();
    }

    /// The whole answer after [`accept`].
    fn answer_late(ui: &Entity<MessageUi>, evidence: Evidence, vcx: &mut VisualTestContext) {
        vcx.update(|window, cx| {
            ui.update(cx, |ui, cx| {
                let outcome = RemovalOutcome {
                    removal: Removal::Accepted,
                    proof_request_id: [7; 16],
                    evidence_request_id: None,
                    evidence,
                };
                ui.removal_answered(outcome, window, cx);
                cx.notify();
            });
        });
        vcx.run_until_parked();
    }

    /// The dialog is closed already, or was another message's: the line under the log says it, until Done.
    #[gpui::test]
    fn a_file_that_stays_is_said_under_the_log(cx: &mut TestAppContext) {
        let (ctx, shell, _, vcx) = asked_over_a_log(cx);
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        let said = |vcx: &mut VisualTestContext| {
            let said = says(vcx);
            [HELD_LATER, ANOTHERS_LATER].map(|w| said.iter().filter(|s| *s == w).count())
        };
        publish_kept((&ctx, &shell), vec![kept(7, 3, true, true)], vcx);
        assert_eq!(said(vcx), [0, 0], "another channel's");
        let both = vec![kept(2, 3, true, false), kept(2, 4, true, true)];
        publish_kept((&ctx, &shell), both, vcx);
        assert_eq!(said(vcx), [1, 1], "each reason once");
        press("moderation-files-told", vcx);
        assert_eq!(said(vcx), [0, 0]);
    }

    /// The other message went, and now the host says that the file is somebody else's: that is news. What was told is not.
    #[gpui::test]
    fn a_new_reason_for_a_file_that_stays_is_said(cx: &mut TestAppContext) {
        let (ctx, shell, _, vcx) = asked_over_a_log(cx);
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        let said = |vcx: &mut VisualTestContext| {
            let said = says(vcx);
            [HELD_LATER, ANOTHERS_LATER].map(|w| said.iter().any(|s| s == w))
        };
        publish_kept((&ctx, &shell), vec![kept(2, 3, true, false)], vcx);
        press("moderation-files-told", vcx);
        assert_eq!(said(vcx), [false, false]);
        publish_kept((&ctx, &shell), vec![kept(2, 3, true, true)], vcx);
        assert_eq!(said(vcx), [false, true]);
        press("moderation-files-told", vcx);
        assert_eq!(said(vcx), [false, false]);
    }

    /// Where no log keeps the reason, the dialog said so, and the end does not ask to send it.
    #[gpui::test]
    fn a_reason_that_is_not_kept_ends_the_dialog(cx: &mut TestAppContext) {
        for (evidence, words) in [
            (Evidence::NoBot, NO_LOG),
            (
                Evidence::Rejected,
                "The moderation log did not take your reason, so it was not kept.",
            ),
        ] {
            let (ctx, ui, vcx) = shell(cx);
            ask(&ctx, &ui, 3, vcx);
            type_reason("rude", vcx);
            answer_with(&ui, Removal::Accepted, evidence, vcx);
            let said = says(vcx);
            let has = |words: &str| said.iter().any(|s| s == words);
            assert!(has("Message removed.") && has(words), "{said:?}");
            assert!(has("Done") && !has("Try again"), "{said:?}");
            press("message-moderate-confirm", vcx);
            assert!(ui.read_with(vcx, |ui, _| ui.moderating.is_none()));
        }
    }

    /// One press, one request: until the answer is there another one does nothing, by the button or by itself.
    #[gpui::test]
    fn a_second_press_sends_nothing(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        ask(&ctx, &ui, 3, vcx);
        type_reason("rude", vcx);
        vcx.update(|window, cx| {
            ui.update(cx, |ui, cx| {
                ui.moderating.as_mut().unwrap().wait(window, cx);
                cx.notify();
            });
        });
        vcx.run_until_parked();
        press("message-moderate-confirm", vcx);
        vcx.update(|window, cx| ui.update(cx, |ui, cx| ui.remove_for_everyone(window, cx)));
        ui.read_with(vcx, |ui, _| {
            let m = ui.moderating.as_ref().unwrap();
            assert_eq!((m.phase, m.sent_reason.as_str()), (ModPhase::Sending, ""));
        });
    }

    /// What becomes of the files, by what the host can do.
    #[gpui::test]
    fn the_whole_message_dialog_says_its_files_go_too(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        for (files, words) in [
            (
                FilesOf::None,
                "The message is removed from #general for everyone.",
            ),
            (
                FilesOf::GoToo,
                "The message is removed from #general for everyone. The files its author uploaded are then deleted from the host, unless another message still shows them. Files somebody else uploaded stay.",
            ),
            (
                FilesOf::Stay,
                "The message is removed from #general for everyone. Its files stay on the host, where Dilla no longer shows them, until the author\u{2019}s app next connects and deletes them.",
            ),
        ] {
            ask(&ctx, &ui, 3, vcx);
            vcx.update(|_, cx| {
                ui.update(cx, |ui, _| {
                    let m = ui.moderating.as_mut().unwrap();
                    let none = matches!(m.subject, RemovalSubject::Message(FilesOf::None));
                    assert!(none, "the message has no files");
                    m.subject = RemovalSubject::Message(files);
                });
            });
            let said = says(vcx);
            assert!(said.iter().any(|s| s == words), "{files:?}: {said:?}");
        }
    }

    /// Cancel and Done give the message's row the focus.
    #[gpui::test]
    fn the_focus_follows_the_dialog(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        let row = vcx.update(|_, cx| cx.focus_handle());
        let ask = |vcx: &mut VisualTestContext| {
            ask(&ctx, &ui, 3, vcx);
            let back = row.clone();
            ui.update(vcx, |ui, _| {
                ui.moderating.as_mut().unwrap().set_back(back);
            });
        };
        let titled = |title: &str, vcx: &mut VisualTestContext| {
            assert!(says(vcx).iter().any(|s| s == title), "{title}");
        };
        ask(vcx);
        titled("Remove this message for everyone?", vcx);
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(ui.read_with(vcx, |ui, _| ui.moderating.is_none()));
        assert!(vcx.update(|window, _| row.is_focused(window)));

        ask(vcx);
        answer(&ui, Removal::Unknown, vcx);
        assert_eq!(focused(&ui, vcx), "act");
        titled("Not confirmed yet", vcx);
        titled("Check again", vcx);
        answer(&ui, Removal::Accepted, vcx);
        titled("Message removed", vcx);
        titled("Done", vcx);
        assert!(!vcx.update(|window, _| row.is_focused(window)));
        press("message-moderate-confirm", vcx);
        assert!(vcx.update(|window, _| row.is_focused(window)));
    }

    #[gpui::test]
    fn nothing_closes_while_the_removal_is_sent(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        ask(&ctx, &ui, 3, vcx);
        vcx.update(|window, cx| {
            ui.update(cx, |ui, cx| {
                ui.moderating.as_mut().unwrap().wait(window, cx);
                cx.notify();
            });
        });
        assert!(says(vcx).iter().any(|s| s == "Removing\u{2026}"));
        assert_eq!(focused(&ui, vcx), "text");
        vcx.simulate_keystrokes("escape");
        ask(&ctx, &ui, 4, vcx);
        ui.read_with(vcx, |ui, _| {
            assert_eq!(ui.moderating.as_ref().unwrap().msg, MessageId([3; 16]));
        });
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
            (Refusal::Clock, CLOCK),
            (Refusal::Other, OTHER),
        ] {
            answer(&ui, Removal::Rejected(why), vcx);
            assert_eq!(alerts(vcx), [said], "{why:?}");
            assert_eq!(reason(&ui, vcx), "rude", "{why:?}: the reason is kept");
            assert_eq!(
                focused(&ui, vcx),
                "act",
                "{why:?}: on Remove, the way to try again"
            );
        }
    }

    /// The retry of an outcome that was unknown ends in the same line.
    #[gpui::test]
    fn a_refused_retry_says_why(cx: &mut TestAppContext) {
        let (ctx, ui, vcx) = shell(cx);
        ask(&ctx, &ui, 3, vcx);
        type_reason("rude", vcx);
        answer(&ui, Removal::Unknown, vcx);
        assert_eq!(alerts(vcx), [UNKNOWN]);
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
                assert_eq!(m.result_key(), "shell.moderation.removed");
                assert_eq!(m.reason_key(), Some("shell.moderation.evidenceSent"));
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
        answer(&ui, Removal::Rejected(Refusal::Other), vcx);
        assert_eq!(alerts(vcx), [OTHER]);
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
