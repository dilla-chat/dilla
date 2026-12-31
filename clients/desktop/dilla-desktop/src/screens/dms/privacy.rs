//! You → Privacy (settings redesign Task 12, README §5): what leaves this device and who you have blocked. Two groups on
//! the redesign's rows: "What leaves this device" (GIFs in direct messages, `attachments::dm_gif_privacy`, and Link
//! previews, the `preview.links` pref) and "Blocked people" with its note, a row per person with Unblock (immediate, no
//! confirm: blocking again undoes it), or the empty card.
//!
//! The contacts moved to Safety numbers ([`super::safety_numbers`]); what a contact's row says is still decided here, in
//! one place: [`TrustLine`] and [`row_text`] read `state::trust::privacy_row` of the client's trust slice (which the
//! client reads from the core only). No row shows a public key; the first-seen paragraph is the comparison dialog's.
//!
//! Automation ids: `privacy-compare-<i>` (row `i`'s Compare in Safety numbers; a probe in the automation build).

use dilla_client::state::AppState;
use dilla_client::state::trust::{PrivacyRow, TrustSummary, privacy_row};
use gpui::{AnyElement, App, InteractiveElement, IntoElement, ParentElement, Styled, Window, div};

use dilla_desktop_ui::components::avatar::Avatar;
use dilla_desktop_ui::components::dms::TrustTone;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::{Leading, SettingsRow};
use dilla_desktop_ui::components::settings::states::EmptyCard;
use dilla_desktop_ui::components::tag::TagTone;
use dilla_desktop_ui::components::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::tokens::settings::GROUP_GAP;

use super::names;
use crate::router::UserSection;
use crate::screens::settings_status::{self, RowKey};
use crate::slots::{SectionId, SlotCx};
use crate::strings::{t, tf};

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

    /// The state as Safety numbers draws it (the prototype's tags): a tag in its tone on the name's line, except
    /// Unlisted, a sentence, which is the row's reason in `--warn` where the hint goes (`None` here).
    pub fn tag_tone(self) -> Option<TagTone> {
        match self {
            Self::Verified => Some(TagTone::Ok),
            Self::NotCompared => Some(TagTone::Neutral),
            Self::Changed => Some(TagTone::Danger),
            Self::Unlisted => None,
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
    /// Compare's accessible name ("Compare safety numbers with {name}"): there is a key to compare in a shared
    /// conversation. The button itself reads "Compare".
    pub compare: Option<String>,
    /// `privacy.noShared` in Compare's place.
    pub note: Option<&'static str>,
    /// The secondary line under the state: `privacy.changedNoKey` for a changed contact in a shared conversation with
    /// no key to compare (review I1: no Compare and no note, so the row says why).
    pub detail: Option<&'static str>,
}

/// [`RowText`] of `record`.
pub fn row_text(state: &AppState, record: &TrustSummary) -> RowText {
    let name = names::contact_name(state, record);
    let row = privacy_row(record);
    let line = trust_line(&row);
    let compare =
        (row.compare || row.alert_compare).then(|| tf("privacy.compare", &[("name", &name)]));
    let detail = (row.changed.is_some() && compare.is_none() && !row.no_shared)
        .then(|| t("privacy.changedNoKey"));
    RowText {
        name,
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
pub(super) fn compare_probe(i: usize) -> impl IntoElement {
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

/// "Blocked people" (T15; README §5): what a block does and that this list stays on this device, then one row per person
/// with Unblock, or the empty card. Unblocking acts at once, with no confirm, and says so (`members::set_blocked`).
fn blocked_group(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> AnyElement {
    let wid = window.window_handle().window_id();
    let people = blocked_people(&ctx.state);
    let group = SettingsGroup::new(
        "privacy-blocked",
        t("settingsRedesign.privacy.group.blocked"),
    )
    .note(t("block.listBody"));
    if people.is_empty() {
        // A list that could not be read is not an empty one (final wave, T9): say so instead.
        let (selector, key) = if ctx.state.blocked_unreadable {
            ("blocked-unreadable", "block.listUnreadable")
        } else {
            ("blocked-empty", "settingsRedesign.privacy.blockedEmpty")
        };
        return crate::screens::settings_reveal::anchored_block(
            "privacy-blocked",
            div()
                .debug_selector(move || selector.to_owned())
                .child(group.card(vec![EmptyCard::new(selector, t(key)).into_any_element()])),
        );
    }
    let rows = people
        .into_iter()
        .enumerate()
        .map(|(i, (name, user))| {
            let (client, state) = (ctx.client.clone(), ctx.state.clone());
            let button = Button::new(("privacy-unblock", i), t("block.unblock"))
                .size(ButtonSize::SettingsRow)
                .variant(ButtonVariant::Default)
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
            let picture = crate::screens::avatars::user_picture(
                wid,
                user,
                dilla_client::features::avatars::FetchPriority::Visible,
                cx,
            );
            let mut row = SettingsRow::new(
                gpui::SharedString::from(format!("privacy-blocked-{i}")),
                name.clone(),
            )
            .leading(Leading::Avatar(
                Avatar::new(("privacy-blocked-avatar", i), name)
                    .picture(picture)
                    .gone(names::person_is_gone(&ctx.state, user))
                    .into_any_element(),
            ));
            // The prototype's "@mira" under the name, when a shared server knows the person's username.
            if let Some(username) = crate::screens::dms::home::member_anywhere(&ctx.state, user)
                .map(|m| m.username.clone())
                .filter(|u| !u.is_empty())
            {
                row = row.hint(tf("workspace.username", &[("username", &username)]));
            }
            row.child(
                div()
                    .debug_selector(move || format!("blocked-{i}-unblock"))
                    .child(button),
            )
            .into_any_element()
        })
        .collect();
    crate::screens::settings_reveal::anchored_block("privacy-blocked", group.card(rows))
}

/// The Link previews row's key in `settings_status` (a fixed name, never a value).
fn link_previews_key() -> RowKey {
    (
        SectionId::User(UserSection::Privacy),
        "link-previews".into(),
    )
}

/// Link previews row of Privacy (off by default, per device): whether this app opens the links its user writes to make a
/// card for them. The hint says what that costs: the site sees this device's address. The switch writes the
/// `preview.links` pref through the preview source at once, and the row says Saved.
pub fn link_previews_row(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let source = crate::screens::messages::previews::source_for(ctx.client.as_ref())?;
    let on = source.enabled();
    let wid = window.window_handle().window_id();
    Some(
        div()
            .debug_selector(|| "privacy-link-previews".to_owned())
            .child(crate::screens::settings_reveal::anchored(
                "privacy-link-previews",
                SettingsRow::new("privacy-link-previews", t("previews.setting"))
                    .hint(t("previews.settingHelp"))
                    .status(settings_status::status(wid, link_previews_key(), cx))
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
                                .on_change(move |v, window, cx| {
                                    // The pref is local and written at once: there is nothing to fail.
                                    source.set_enabled(v);
                                    settings_status::mark_saved(
                                        window.window_handle().window_id(),
                                        link_previews_key(),
                                        cx,
                                    );
                                    cx.refresh_windows();
                                }),
                            ),
                    ),
            ))
            .into_any_element(),
    )
}

/// The Privacy section.
pub fn section(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> AnyElement {
    let leaves: Vec<AnyElement> = crate::screens::attachments::dm_gif_privacy(ctx, window, cx)
        .into_iter()
        .chain(link_previews_row(ctx, window, cx))
        .collect();
    let mut groups = div().flex().flex_col().gap(GROUP_GAP);
    if !leaves.is_empty() {
        groups = groups.child(
            SettingsGroup::new("privacy-leaves", t("settingsRedesign.privacy.group.leaves"))
                .card(leaves),
        );
    }
    groups = groups.child(blocked_group(ctx, window, cx));
    div()
        .id("privacy")
        .flex()
        .flex_col()
        .child(
            Section::new(section_head(
                t("settingsRedesign.nav.group.privacy"),
                t("privacy.section"),
                t("settingsRedesign.privacy.intro"),
            ))
            .block(groups)
            .into_div(),
        )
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

    /// Safety numbers' tags (the prototype): changed in danger, verified in ok, first seen neutral; Unlisted is a
    /// sentence, so the row's warn reason, not a tag.
    #[test]
    fn each_line_has_its_tag_tone() {
        assert_eq!(TrustLine::Changed.tag_tone(), Some(TagTone::Danger));
        assert_eq!(TrustLine::Verified.tag_tone(), Some(TagTone::Ok));
        assert_eq!(TrustLine::NotCompared.tag_tone(), Some(TagTone::Neutral));
        assert_eq!(TrustLine::Unlisted.tag_tone(), None);
    }

    /// No row shows a public key (D10): neither the pinned key nor a changed one is in any of a row's texts.
    #[test]
    fn no_row_shows_a_key() {
        for (r, _) in every_state() {
            let text = row_text(&AppState::default(), &r);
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
            let text = row_text(&AppState::default(), &r);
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
        assert_eq!(
            row_text(&AppState::default(), &no_key).detail,
            Some(t("privacy.changedNoKey"))
        );
        for (r, line) in every_state() {
            let text = row_text(&AppState::default(), &r);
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
