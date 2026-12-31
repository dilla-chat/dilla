//! What the people who run the host do with a report: close it or open it again, with a note for the audit trail.

use std::cell::Cell;
use std::rc::Rc;

use dilla_client::features::reports::{MAX_NOTE, Report, ReportStatus, note_fits};
use dilla_client::features::server_admin::AdminError;
use dilla_client::state::ReportId;
use dilla_desktop_ui::a11y::{Accessible, Live, Role, announce};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::icon::Icon;
use dilla_desktop_ui::icon_names::IconName;
use dilla_desktop_ui::text::{flow_paragraph, line, wrap_ranges};
use dilla_desktop_ui::tokens::{color, font, text};
use gpui::{
    AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Styled,
    Subscription, Window, div, px,
};
use gpui_component::input::{InputEvent, TextareaState};

use super::open::{Pads, small};
use super::{Queue, Room, find};
use crate::screens::bytes_field::BytesField;
use crate::screens::messages::report::grouped;
use crate::strings::{t, tf};

/// The field's edge and padding on both sides, and what its editor keeps free at a line's end.
const FIELD_X: f32 = 2.0 * 13.0 + 10.0;

/// The note of one report, as typed.
pub(super) struct Note {
    pub field: Entity<TextareaState>,
    _typed: Subscription,
}

/// What became of a change that the host did not confirm.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fate {
    NotTaken,
    /// The host may have taken it: also when a later try of the same was refused, or never left.
    Unsure,
    /// The report has the status that was chosen, by this person or by somebody else. The note may be lost.
    NoteUnsure,
}

/// The last change of a report, when the host did not confirm it.
#[derive(Clone, Copy)]
pub(super) struct Unsaved {
    seen: ReportStatus,
    to: ReportStatus,
    fate: Fate,
    words: &'static str,
}

/// The notes as the settings' open section: what was typed is asked about before the page is left. They have no draft bar,
/// since the report's own buttons send them.
pub(super) struct Notes(pub Rc<Cell<bool>>);

impl crate::edit_state::Section for Notes {
    fn save(&mut self) -> bool {
        false
    }

    fn reset(&mut self) {
        self.0.set(true);
    }

    fn has_bar(&self) -> bool {
        false
    }
}

impl Queue {
    /// Tells the settings whether a note is typed that was not sent, and drops the notes when they were told to.
    pub(super) fn publish_notes(&mut self, cx: &mut Context<Self>) {
        if self.dropped.take() {
            self.kept.notes.clear();
        }
        let typed = |id: &ReportId| !self.note_text(*id, cx).is_empty();
        let dirty = self.kept.notes.keys().any(typed);
        let Some(ws) = &self.ctx.workspace else {
            return;
        };
        let mut ws = ws.borrow_mut();
        ws.attach(Box::new(Notes(self.dropped.clone())));
        ws.publish(crate::edit_state::Flags {
            dirty,
            busy: dirty && self.kept.saving.is_some(),
            can_save: false,
        });
    }

    /// The note of report `id`, empty at first. It stays while the page does, also when the report is closed.
    fn note(
        &mut self,
        id: ReportId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(note) = self.kept.notes.get(&id) {
            return note.field.clone();
        }
        let field = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder(t("hostReports.note.placeholder"))
        });
        let typed = cx.subscribe(&field, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        self.kept.notes.insert(
            id,
            Note {
                field: field.clone(),
                _typed: typed,
            },
        );
        field
    }

    /// The note as it would be sent: the host takes no NUL, and nobody types one.
    fn note_text(&self, id: ReportId, cx: &gpui::App) -> String {
        self.kept
            .notes
            .get(&id)
            .map_or_else(String::new, |n| n.field.read(cx).value().replace('\0', ""))
    }

    pub(super) fn foot_of_report(
        &mut self,
        r: &Report,
        room: Room,
        pads: Pads,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let field = self.note(r.id, window, cx);
        let note = self.note_text(r.id, cx);
        let (used, max) = (grouped(note.len()), grouped(MAX_NOTE));
        let numbers = [("n", used.as_str()), ("max", max.as_str())];
        let fits = note_fits(&note);
        let count = tf(
            match note.len() {
                n if n > MAX_NOTE => "hostReports.note.over",
                MAX_NOTE => "hostReports.note.full",
                _ => "hostReports.note.count",
            },
            &numbers,
        );
        let lines: usize = note
            .split('\n')
            .map(|l| wrap_ranges(l, text::INPUT, width - FIELD_X).len().max(1))
            .sum();
        // One line high, or two.
        let height = (lines as f32 * BytesField::LINE + 2.0 * BytesField::PAD_Y + 2.0)
            .clamp(BytesField::ONE_LINE, BytesField::TWO_LINES);
        let entry = BytesField {
            id: format!("host-report-note-{}", r.id.hex()).into(),
            label: t("hostReports.note"),
            named: tf("hostReports.note.said", &[("count", &count)]),
            field,
            count,
            tone: if fits { color::FG_2 } else { color::DANGER },
            read: false,
            height,
        };
        let failed = self
            .kept
            .unsaved
            .get(&r.id)
            .map(|Unsaved { words, .. }| *words)
            .map(|words| {
                div()
                    .id("host-report-unsaved")
                    .a11y(Role::Alert, words)
                    .live(Live::Assertive)
                    .flex()
                    .gap(px(super::len::NARROW_GAP))
                    .child(
                        div().flex_none().pt(px(super::len::GLYPH_DROP)).child(
                            Icon::new(IconName::TriangleAlert)
                                .size(px(super::len::ALERT_GLYPH))
                                .color(color::DANGER),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            flow_paragraph(words, text::UI, 18.0, color::DANGER)
                                .weight(font::WEIGHT_LABEL),
                        ),
                    )
            });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(super::len::BUTTON_GAP))
            .px(px(pads.x))
            .py(px(pads.foot))
            .border_t_1()
            .border_color(color::HAIRLINE)
            .child(entry)
            .child(small(t("hostReports.note.hint")))
            .children(failed)
            .child(self.actions(r, room, fits, cx))
    }

    fn actions(
        &self,
        r: &Report,
        room: Room,
        fits: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let going = self
            .kept
            .saving
            .filter(|(id, _)| *id == r.id)
            .map(|(_, to)| to);
        let blocked = !fits || self.kept.saving.is_some();
        let open = r.status == ReportStatus::Open;
        let button = |id: &'static str, to: ReportStatus, idle: &str, busy: &str| {
            let words = if going == Some(to) { busy } else { idle };
            Button::new(id, t(words))
                .size(ButtonSize::SettingsRow)
                .blocked(blocked)
        };
        // The first action keeps its focus when the other set takes its place.
        let first = match open {
            true => button(
                "host-report-act",
                ReportStatus::Resolved,
                "hostReports.resolve",
                "hostReports.resolving",
            )
            .variant(ButtonVariant::Accent)
            .on_click(cx.listener(|q, _, window, cx| {
                q.change(ReportStatus::Resolved, window, cx);
            })),
            false => button(
                "host-report-act",
                ReportStatus::Open,
                "hostReports.reopen",
                "hostReports.reopening",
            )
            .on_click(cx.listener(|q, _, window, cx| {
                q.change(ReportStatus::Open, window, cx);
            })),
        }
        .focus_handle(&self.act);
        let second = open.then(|| {
            button(
                "host-report-dismiss",
                ReportStatus::Dismissed,
                "hostReports.dismiss",
                "hostReports.dismissing",
            )
            .focus_handle(&self.dismiss)
            .on_click(cx.listener(|q, _, window, cx| {
                q.change(ReportStatus::Dismissed, window, cx);
            }))
        });
        let aside = |words: &'static str| {
            dilla_desktop_ui::a11y::paragraph(words, line(words, text::XS, 16.0, color::FG_2))
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(super::len::BUTTON_GAP))
            .child(first)
            .children(second)
            .children((!open).then(|| aside(t("hostReports.closed.only"))))
            .children(
                (!room.one).then(|| div().ml_auto().child(aside(t("hostReports.actsOnNobody")))),
            )
    }

    /// Resolve, Dismiss or Open again was pressed.
    fn change(&mut self, to: ReportStatus, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(id), Some(desk), None) = (self.kept.opened, self.desk.clone(), self.kept.saving)
        else {
            return;
        };
        let note = self.note_text(id, cx);
        if !note_fits(&note) {
            let numbers = [("n", &*grouped(note.len())), ("max", &*grouped(MAX_NOTE))];
            return announce(tf("hostReports.note.over", &numbers), window, cx);
        }
        let Some(seen) = self.report(id).map(|r| r.status) else {
            return;
        };
        self.kept.saving = Some((id, to));
        // An earlier try of the same may have been taken, whatever this one comes to.
        let earlier = self.kept.unsaved.remove(&id);
        let in_doubt = earlier.is_some_and(|u| u.to == to && u.fate == Fate::Unsure);
        // A list that is on its way may be from before this change.
        self.read += 1;
        cx.notify();
        let run = self.run;
        let answer = desk.set_status(id, seen, to, note);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |q, window, cx| {
                if q.run == run {
                    q.changed(id, (seen, to, in_doubt), answer, window, cx);
                }
            });
        })
        .detach();
    }

    fn changed(
        &mut self,
        id: ReportId,
        (seen, to, in_doubt): (ReportStatus, ReportStatus, bool),
        answer: Result<(), AdminError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.kept.saving = None;
        cx.notify();
        match answer {
            Ok(()) => {}
            Err(e) if e.forbidden() => return self.refused(window, cx),
            // It was closed long ago and the host has deleted it.
            Err(e) if e.status_is(404) => {
                self.gone(&[id], window, cx);
                return self.read_again(window, cx);
            }
            Err(e) => {
                // The note stays as it is, for another try.
                let mut words = find::change_failure(&e, to);
                let unsure = t("hostReports.error.unsure");
                // Only that another report is open is said by the host as it is now.
                if in_doubt && words != t("hostReports.error.another") {
                    words = unsure;
                }
                let fate = match words == unsure {
                    true => Fate::Unsure,
                    false => Fate::NotTaken,
                };
                let change = Unsaved {
                    seen,
                    to,
                    fate,
                    words,
                };
                self.kept.unsaved.insert(id, change);
                return self.read_again(window, cx);
            }
        }
        self.taken(id, to, window, cx);
        self.read_again(window, cx);
    }

    /// What the list says now of the changes that were not taken, or may have been.
    pub(super) fn settle_unsaved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (id, u) in std::mem::take(&mut self.kept.unsaved) {
            let Some(now) = self.report(id).map(|r| r.status) else {
                continue;
            };
            let kept = match u.fate {
                Fate::NoteUnsure if now == u.to => u,
                // The report says how it is; what became of the choice does not matter any more.
                Fate::NoteUnsure => continue,
                _ if now == u.seen => u,
                Fate::NotTaken => Unsaved {
                    words: find::already(now),
                    ..u
                },
                Fate::Unsure if now != u.to => continue,
                Fate::Unsure if self.note_text(id, cx).is_empty() => {
                    self.taken(id, u.to, window, cx);
                    continue;
                }
                Fate::Unsure => Unsaved {
                    fate: Fate::NoteUnsure,
                    words: find::note_unsure(now),
                    ..u
                },
            };
            self.kept.unsaved.insert(id, kept);
        }
    }

    /// The report has the status that the person chose.
    fn taken(
        &mut self,
        id: ReportId,
        to: ReportStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had = self.keyboard(window, cx);
        if let Some(r) = self.kept.reports.iter_mut().find(|r| r.id == id) {
            r.status = to;
        }
        // It went to the audit trail and is not shown here again.
        self.kept.notes.remove(&id);
        if self.kept.opened == Some(id) {
            // The words of a removed message are asked for anew each time.
            self.kept.asked = super::Asked::default();
            self.hide_what_went(window, cx);
        }
        self.keep_keyboard(had, window, cx);
        self.count(window, cx);
        announce(
            t(match to {
                ReportStatus::Resolved => "hostReports.said.resolved",
                ReportStatus::Dismissed => "hostReports.said.dismissed",
                ReportStatus::Open | ReportStatus::Other => "hostReports.said.reopened",
            }),
            window,
            cx,
        );
    }
}
