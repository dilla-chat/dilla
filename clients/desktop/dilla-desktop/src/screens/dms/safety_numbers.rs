//! You → Safety numbers (the settings redesign, design §2 and §5; plan 2026-12-17 Task 12): the people you share
//! conversations with, split out of Privacy. One group, "People", with its count in the heading line; a row per contact
//! this device pinned: the avatar, the name with its state as a tag (Unlisted: the reason in `--warn`), and "Compare",
//! whose accessible name keeps the long form "Compare safety numbers with {name}". Compare opens the same comparison
//! dialog (`compare::open`); what each row offers is `privacy::row_text`, unchanged. No row shows a public key.
//!
//! Debug selectors: `trust-<i>` (a row), `trust-<i>-avatar`, `trust-<i>-compare`, `trust-<i>-note`; the row's own are
//! `settings-row-trust-<i>-*` (its text, tag and hint). Automation ids: `privacy-compare-<i>`.

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, Window,
    div, px,
};

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::avatar::Avatar;
use dilla_desktop_ui::components::dms::trust_note;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::{Leading, SettingsRow};
use dilla_desktop_ui::components::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::text::{line, line_height};
use dilla_desktop_ui::tokens::{color, settings, text};
use gpui::StatefulInteractiveElement as _;

use crate::router::UserSection;
use crate::screens::settings_map;
use crate::slots::{SectionId, SlotCx};
use crate::strings::{t, tf};

use super::privacy::{compare_handle, row_text};
use super::{compare, names};

struct Heading(gpui::FocusHandle);

/// The empty card's padding above and below its two lines (states.html "Empty lists", as `EmptyCard`).
const EMPTY_PAD_Y: f32 = 24.0;

/// "{n} people", or "1 person".
pub fn count_label(n: usize) -> String {
    if n == 1 {
        t("settingsRedesign.safety.count.one").to_owned()
    } else {
        tf(
            "settingsRedesign.safety.count.other",
            &[("n", &n.to_string())],
        )
    }
}

/// The heading line's count (11 `--fg-2`), said as text.
fn count(n: usize) -> AnyElement {
    let label: SharedString = count_label(n).into();
    dilla_desktop_ui::a11y::paragraph(
        label.clone(),
        line(label, text::XS, line_height(text::XS, 1.4), color::FG_2),
    )
    .debug_selector(|| "safety-count".to_owned())
    .into_any_element()
}

/// "Nobody to compare with yet." over "Open a conversation with someone first.", centred in the card.
fn empty() -> AnyElement {
    let sentence = |key: &'static str| {
        dilla_desktop_ui::a11y::paragraph(
            t(key),
            line(t(key), text::UI, line_height(text::UI, 1.5), color::FG_2),
        )
    };
    div()
        .id("safety-empty")
        .debug_selector(|| "safety-empty".to_owned())
        .flex()
        .flex_col()
        .items_center()
        .w_full()
        .px(settings::ROW_PAD_X)
        .py(px(EMPTY_PAD_Y))
        .child(sentence("settingsRedesign.safety.empty"))
        .child(sentence("settingsRedesign.safety.emptyHint"))
        .into_any_element()
}

/// Draws the Safety numbers section.
pub fn section(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> AnyElement {
    // Where focus goes back to when the comparison closes and its Compare is gone.
    let heading = window
        .use_keyed_state("safety-heading", cx, |_, cx| {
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
    let rows: Vec<AnyElement> = contacts
        .into_iter()
        .enumerate()
        .map(|(i, record)| {
            let text = row_text(&ctx.state, &record);
            let picture = crate::screens::avatars::user_picture(
                wid,
                record.user_id,
                dilla_client::features::avatars::FetchPriority::Visible,
                cx,
            );
            let mut row =
                SettingsRow::new(SharedString::from(format!("trust-{i}")), text.name.clone())
                    .leading(Leading::Avatar(
                        div()
                            .debug_selector(move || format!("trust-{i}-avatar"))
                            .child(
                                Avatar::new(("trust-avatar", i), text.name.clone())
                                    .picture(picture)
                                    .gone(names::contact_is_gone(&ctx.state, &record)),
                            )
                            .into_any_element(),
                    ));
            row = match text.line.tag_tone() {
                Some(tone) => row.tag(text.state).tag_tone(tone),
                None => row.reason(text.state.into()),
            };
            if let Some(detail) = text.detail {
                row = row.hint(detail);
            }
            if let Some(name) = text.compare {
                let (record, client) = (record.clone(), ctx.client.clone());
                let button =
                    Button::new(("privacy-compare", i), t("settingsRedesign.safety.compare"))
                        .a11y_name(name)
                        .size(ButtonSize::SettingsRow)
                        .variant(ButtonVariant::Default)
                        .focus_handle(&compare_handle(wid, i, cx))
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
                let wrap = wrap.child(super::privacy::compare_probe(i));
                row = row.child(wrap);
            } else if let Some(note) = text.note {
                row = row.child(trust_note(note).debug_selector(move || format!("trust-{i}-note")));
            }
            div()
                .debug_selector(move || format!("trust-{i}"))
                .child(row)
                .into_any_element()
        })
        .collect();
    let people = SettingsGroup::new("safety-people", t("settingsRedesign.safety.group.people"))
        .right(count(n))
        .card(if rows.is_empty() { vec![empty()] } else { rows });
    let title = settings_map::label(SectionId::User(UserSection::SafetyNumbers), false);
    div()
        .id("safety-numbers")
        .flex()
        .flex_col()
        .child(
            // W-11: after an approval focus lands here, on a heading named by the section's title.
            Section::new(
                div().child(
                    div()
                        .id("safety-heading")
                        .flex()
                        .flex_col()
                        .a11y(Role::Heading, title)
                        .aria_level(1)
                        .track_focus(&heading)
                        .child(section_head(
                            t("settingsRedesign.nav.group.privacy"),
                            title,
                            t("settingsRedesign.safety.intro"),
                        )),
                ),
            )
            .block(crate::screens::settings_reveal::anchored_block(
                "safety-compare",
                people,
            ))
            .into_div(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_says_people_or_one_person() {
        assert_eq!(count_label(0), "0 people");
        assert_eq!(count_label(1), "1 person");
        assert_eq!(count_label(3), "3 people");
    }
}
