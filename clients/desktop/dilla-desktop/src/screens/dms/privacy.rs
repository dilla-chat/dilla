//! Settings → Privacy (settings/Privacy.tsx; desktop polish 1, D10): the heading and its intro, the DM GIF consent
//! (Task 12's `dm_gif_privacy`), then every contact this device pinned as one row of one bordered group, each with one
//! quiet state line ([`TrustLine`]) and its Compare on the right. Which state a row is in is `state::trust::privacy_row`
//! of the client's trust slice, which the client reads from the core only; this file decides only how it reads. No row
//! shows a public key, and the first-seen paragraph is the comparison dialog's.
//!
//! Automation ids: `privacy-heading`, `trust-<i>` (a contact's row), `privacy-compare-<i>` (row `i`'s Compare; a probe in
//! the automation build).

use dilla_client::state::trust::{PrivacyRow, TrustSummary, privacy_row};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px,
};

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::dms::{TrustRow, TrustTone, trust_note};
use dilla_desktop_ui::components::settings::frame::{section_header, section_width};
use dilla_desktop_ui::components::settings::row::GroupPosition;
use dilla_desktop_ui::components::{Button, ButtonVariant};
use gpui::StatefulInteractiveElement as _;

use crate::slots::SlotCx;
use crate::strings::{t, tf};

use super::compare;

struct Heading(gpui::FocusHandle);

/// A contact's one state line (D10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustLine {
    /// Compared and marked as verified.
    Verified,
    /// First seen here, never compared.
    NotCompared,
    /// The identity changed since it was pinned (with or without a key to compare).
    Changed,
    /// This device is not on the contact's device list.
    Unlisted,
}

impl TrustLine {
    /// The line's `strings.rs` key.
    pub fn key(self) -> &'static str {
        match self {
            Self::Verified => "privacy.state.verified",
            Self::NotCompared => "privacy.state.notCompared",
            Self::Changed => "privacy.state.changed",
            Self::Unlisted => "privacy.unlisted",
        }
    }

    /// The line's tone.
    pub fn tone(self) -> TrustTone {
        match self {
            Self::Verified => TrustTone::Label,
            Self::NotCompared => TrustTone::Muted,
            Self::Changed => TrustTone::Danger,
            Self::Unlisted => TrustTone::Warn,
        }
    }
}

/// The one line `row` reads as. A changed identity wins over every other state (it is the one that must be clear),
/// then unlisted, then verified; the rest were first seen here.
pub fn trust_line(row: &PrivacyRow) -> TrustLine {
    if row.changed.is_some() {
        TrustLine::Changed
    } else if row.unlisted {
        TrustLine::Unlisted
    } else if row.verified_key.is_some() {
        TrustLine::Verified
    } else {
        TrustLine::NotCompared
    }
}

/// What one contact's row says, as text: its name, its state line, and either Compare's label or the note in its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowText {
    pub name: String,
    pub line: TrustLine,
    pub state: &'static str,
    /// Compare's label: there is a key to compare in a shared conversation.
    pub compare: Option<String>,
    /// `privacy.noShared` in Compare's place.
    pub note: Option<&'static str>,
    /// The secondary line under the state: `privacy.changedNoKey` for a changed contact in a shared conversation with
    /// no key to compare (review I1: no Compare and no note, so the row says why).
    pub detail: Option<&'static str>,
}

/// [`RowText`] of `record`.
pub fn row_text(record: &TrustSummary) -> RowText {
    let row = privacy_row(record);
    let line = trust_line(&row);
    let compare = (row.compare || row.alert_compare)
        .then(|| tf("privacy.compare", &[("name", &record.name)]));
    let detail = (row.changed.is_some() && compare.is_none() && !row.no_shared)
        .then(|| t("privacy.changedNoKey"));
    RowText {
        name: record.name.clone(),
        line,
        state: t(line.key()),
        compare,
        note: row.no_shared.then(|| t("privacy.noShared")),
        detail,
    }
}

/// The Compare buttons' focus handles of one window, by row (kept across frames so focus survives a redraw; per window,
/// final review sweep: a handle is never another window's).
#[derive(Default)]
struct CompareFocus(Vec<gpui::FocusHandle>);

/// The focus handle of row `i`'s Compare button in window `wid`.
pub fn compare_handle(wid: gpui::WindowId, i: usize, cx: &mut App) -> gpui::FocusHandle {
    while crate::per_window::get_mut::<CompareFocus>(wid, cx).0.len() <= i {
        let h = cx.focus_handle().tab_stop(true);
        crate::per_window::get_mut::<CompareFocus>(wid, cx)
            .0
            .push(h);
    }
    crate::per_window::get_mut::<CompareFocus>(wid, cx).0[i].clone()
}

/// The automation probe of row `i`'s Compare: `privacy-compare-<i>`, interned so a row keeps one `&'static str`.
#[cfg(feature = "automation")]
fn compare_probe(i: usize) -> impl IntoElement {
    use std::cell::RefCell;
    thread_local! {
        // App-wide by design: interned automation ids (element names, never a client handle).
        static IDS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }
    let id = IDS.with(|ids| {
        let mut ids = ids.borrow_mut();
        while ids.len() <= i {
            let n = ids.len();
            ids.push(Box::leak(format!("privacy-compare-{n}").into_boxed_str()));
        }
        ids[i]
    });
    crate::automation::bounds_probe(id)
}

/// The people this device blocked, as the list shows them: name and id, by name (T15).
pub fn blocked_people(
    state: &dilla_client::state::AppState,
) -> Vec<(String, dilla_client::state::UserId)> {
    let mut people: Vec<_> = state
        .blocked
        .iter()
        .map(|u| (crate::screens::members::person_name(state, *u), *u))
        .collect();
    people.sort_by_key(|(name, _)| name.to_lowercase());
    people
}

/// The space under "Blocked people"'s explanation, before its rows (a settings group's body gap, 12px).
const BLOCKED_BODY_GAP: f32 = 12.0;

/// "Blocked people" (T15): what a block does and that this list stays on this device, then one row per person with
/// Unblock, or the empty line. Unblocking acts at once and says so.
fn blocked_list(ctx: &SlotCx) -> AnyElement {
    use dilla_desktop_ui::components::settings::frame::group_heading;
    use dilla_desktop_ui::components::settings::row::SettingsRow;
    use dilla_desktop_ui::tokens::{color, text};
    let people = blocked_people(&ctx.state);
    let n = people.len();
    let rows = people.into_iter().enumerate().map(|(i, (name, user))| {
        let (client, state) = (ctx.client.clone(), ctx.state.clone());
        let button = Button::new(("privacy-unblock", i), t("block.unblock"))
            .variant(ButtonVariant::Ghost)
            .on_click(
                move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                    crate::screens::members::set_blocked(
                        client.as_deref(),
                        &state,
                        user,
                        false,
                        window,
                        cx,
                    );
                },
            );
        SettingsRow::new(("privacy-blocked", i), name)
            .position(GroupPosition::of(i, n))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .debug_selector(move || format!("blocked-{i}-unblock"))
                    .child(button),
            )
    });
    div()
        .id("privacy-blocked")
        .flex()
        .flex_col()
        .child(group_heading(t("block.listTitle")))
        .child(
            div()
                .pb(px(BLOCKED_BODY_GAP))
                .child(dilla_desktop_ui::text::flow_paragraph(
                    t("block.listBody"),
                    text::UI,
                    dilla_desktop_ui::text::root_line_height(text::UI),
                    color::FG_2,
                )),
        )
        .child(if n == 0 {
            // A list that could not be read is not an empty one (final wave, T9): say so instead.
            let (selector, key) = if ctx.state.blocked_unreadable {
                ("blocked-unreadable", "block.listUnreadable")
            } else {
                ("blocked-empty", "block.listEmpty")
            };
            div()
                .debug_selector(move || selector.to_owned())
                .child(dilla_desktop_ui::text::flow_paragraph(
                    t(key),
                    text::SM,
                    dilla_desktop_ui::text::root_line_height(text::SM),
                    color::FG_3,
                ))
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(px(section_width(false)))
                .children(rows)
                .into_any_element()
        })
        .into_any_element()
}

/// Link previews row of Privacy (off by default, per device): whether this app opens the links its user writes to make a
/// card for them. The hint says what that costs: the site sees this device's address.
pub fn link_previews_row(ctx: &SlotCx) -> Option<AnyElement> {
    let source = crate::screens::messages::previews::source_for(ctx.client.as_ref())?;
    let on = source.enabled();
    Some(
        div()
            .debug_selector(|| "privacy-link-previews".to_owned())
            .child(
                dilla_desktop_ui::components::settings::row::SettingsRow::new(
                    "privacy-link-previews",
                    t("previews.setting"),
                )
                .icon(dilla_desktop_ui::IconName::Link)
                .hint(t("previews.settingHelp"))
                .child(
                    div()
                        .debug_selector(|| "privacy-link-previews-toggle".to_owned())
                        .child(
                            dilla_desktop_ui::components::toggle::Toggle::new(
                                "privacy-link-previews-toggle",
                                t("previews.setting"),
                                on,
                            )
                            .fit(dilla_desktop_ui::components::toggle::Fit::Row)
                            .on_change(move |v, _, cx| {
                                source.set_enabled(v);
                                cx.refresh_windows();
                            }),
                        ),
                )
                .position(GroupPosition::Only),
            )
            .into_any_element(),
    )
}

/// The Privacy section.
pub fn section(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> AnyElement {
    let heading = window
        .use_keyed_state("privacy-heading", cx, |_, cx| {
            Heading(cx.focus_handle().tab_stop(false))
        })
        .read(cx)
        .0
        .clone();
    let wid = window.window_handle().window_id();
    compare::set_heading(wid, heading.clone(), cx);
    if let Some(client) = &ctx.client {
        client.trust().start();
    }
    let contacts = ctx.state.trust.contacts.clone();
    let n = contacts.len();
    let handles: Vec<gpui::FocusHandle> = (0..n).map(|i| compare_handle(wid, i, cx)).collect();
    let rows: Vec<_> = contacts
        .into_iter()
        .enumerate()
        .map(|(i, record)| {
            let text = row_text(&record);
            let mut row = TrustRow::new(i, text.name, text.state, text.line.tone())
                .position(GroupPosition::of(i, n))
                .picture(crate::screens::avatars::user_picture(
                    wid,
                    record.user_id,
                    dilla_client::features::avatars::FetchPriority::Visible,
                    cx,
                ));
            if let Some(detail) = text.detail {
                row = row.detail(detail);
            }
            if let Some(label) = text.compare {
                let (record, client) = (record.clone(), ctx.client.clone());
                let button = Button::new(("privacy-compare", i), label)
                    .variant(ButtonVariant::Ghost)
                    .focus_handle(&handles[i])
                    .on_click(
                        move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                            compare::open(
                                window.window_handle().window_id(),
                                &record,
                                client.clone(),
                                cx,
                            );
                        },
                    );
                // The automation's probe over the button: a column of its own, so the button keeps its width.
                let wrap = div()
                    .relative()
                    .flex()
                    .flex_col()
                    .debug_selector(move || format!("trust-{i}-compare"))
                    .child(button);
                #[cfg(feature = "automation")]
                let wrap = wrap.child(compare_probe(i));
                row = row.child(wrap);
            } else if let Some(note) = text.note {
                row = row.child(trust_note(note));
            }
            row
        })
        .collect();
    div()
        .id("privacy")
        .flex()
        .flex_col()
        .child(
            div()
                .id("privacy-heading")
                .a11y(Role::Heading, t("privacy.section"))
                .aria_level(1)
                .track_focus(&heading)
                .child(section_header(
                    t("privacy.section"),
                    Some(t("privacy.body")),
                )),
        )
        .children(crate::screens::attachments::dm_gif_privacy(ctx, window, cx))
        .children(link_previews_row(ctx))
        // One bordered group: the rows touch, hairlines between them, within the settings column's 720px.
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(px(section_width(false)))
                .children(rows),
        )
        .child(blocked_list(ctx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use dilla_client::state::UserId;
    use dilla_client::state::trust::TrustBlock;

    use super::*;

    fn record(name: &str) -> TrustSummary {
        TrustSummary {
            user_id: UserId([7; 16]),
            name: name.into(),
            shared: true,
            umk: "ab".repeat(32),
            first_seen: 1,
            verified: false,
            changed_umk: None,
            unlisted: false,
            removed_in: Vec::new(),
            blocked: None,
        }
    }

    /// Every state `privacy_row` decides, as (record, its line).
    fn every_state() -> Vec<(TrustSummary, TrustLine)> {
        let first_seen = record("Lin");
        let mut verified = record("Björn");
        verified.verified = true;
        let mut changed = record("Mira");
        changed.changed_umk = Some("cd".repeat(32));
        let mut changed_no_key = record("Mira");
        changed_no_key.blocked = Some(TrustBlock::UmkChanged);
        let mut changed_unshared = changed.clone();
        changed_unshared.shared = false;
        let mut changed_verified = changed.clone();
        changed_verified.verified = true;
        let mut unlisted = record("Ola");
        unlisted.unlisted = true;
        let mut unlisted_changed = changed.clone();
        unlisted_changed.unlisted = true;
        let mut unshared = record("Ed");
        unshared.shared = false;
        vec![
            (first_seen, TrustLine::NotCompared),
            (verified, TrustLine::Verified),
            (changed, TrustLine::Changed),
            (changed_no_key, TrustLine::Changed),
            (changed_unshared, TrustLine::Changed),
            (changed_verified, TrustLine::Changed),
            (unlisted, TrustLine::Unlisted),
            (unlisted_changed, TrustLine::Changed),
            (unshared, TrustLine::NotCompared),
        ]
    }

    #[test]
    fn trust_line_names_each_privacy_row_state() {
        for (r, line) in every_state() {
            assert_eq!(trust_line(&privacy_row(&r)), line, "{line:?}");
        }
    }

    #[test]
    fn each_line_has_its_copy_and_tone() {
        let lines = [
            (TrustLine::Verified, "Verified", TrustTone::Label),
            (TrustLine::NotCompared, "Not compared yet", TrustTone::Muted),
            (
                TrustLine::Changed,
                "Safety number changed",
                TrustTone::Danger,
            ),
            (TrustLine::Unlisted, t("privacy.unlisted"), TrustTone::Warn),
        ];
        for (line, copy, tone) in lines {
            assert_eq!(t(line.key()), copy);
            assert_eq!(line.tone(), tone);
        }
    }

    /// No row shows a public key (D10): neither the pinned key nor a changed one is in any of a row's texts.
    #[test]
    fn no_row_shows_a_key() {
        for (r, _) in every_state() {
            let text = row_text(&r);
            let shown = [
                Some(text.name.as_str()),
                Some(text.state),
                text.compare.as_deref(),
                text.note,
                text.detail,
            ];
            for s in shown.into_iter().flatten() {
                assert!(!s.contains(&r.umk), "the pinned key in {s:?}");
                if let Some(k) = &r.changed_umk {
                    assert!(!s.contains(k.as_str()), "the changed key in {s:?}");
                }
            }
        }
    }

    /// Compare stands where `privacy_row` offers a comparison (its ghost button, or a changed contact's alert's), and the
    /// no-conversation note stands in its place where nothing is shared.
    #[test]
    fn compare_follows_privacy_row() {
        for (r, line) in every_state() {
            let row = privacy_row(&r);
            let text = row_text(&r);
            assert_eq!(
                text.compare.is_some(),
                row.compare || row.alert_compare,
                "{line:?}"
            );
            assert_eq!(text.note.is_some(), row.no_shared, "{line:?}");
        }
    }

    /// Review I1: only a changed contact in a shared conversation with no key to compare carries the reason line, and
    /// every changed row offers one of Compare, the not-shared note or that reason. (An unlisted row's state line is its
    /// own reason.)
    #[test]
    fn a_changed_row_without_a_key_says_why() {
        let mut no_key = record("Mira");
        no_key.blocked = Some(TrustBlock::UmkChanged);
        assert_eq!(row_text(&no_key).detail, Some(t("privacy.changedNoKey")));
        for (r, line) in every_state() {
            let text = row_text(&r);
            let expected = r.is_changed() && r.changed_umk.is_none() && r.shared;
            assert_eq!(text.detail.is_some(), expected, "{line:?}");
            if line == TrustLine::Changed {
                assert!(
                    text.compare.is_some() || text.note.is_some() || text.detail.is_some(),
                    "{line:?}: a changed row with nothing to do and no reason"
                );
            }
        }
    }
}
