//! The Diagnostics settings section (packages/web/src/screens/settings/Diagnostics.tsx): the facts as settings rows, the
//! slowest socket requests, the last 20 stable codes and Copy codes.
//!
//! Device-local and code-only (L-TS-43): what is drawn and what Copy writes come from [`dilla_client::state::diagnostics`]
//! and the connection slice, nothing else.

use dilla_client::features::diagnostics::{copy_text, stable_code};
use dilla_client::state::diagnostics::{ErrorEntry, RouteTiming};
use dilla_client::state::{AppState, ConnectionStatus};
use gpui::{
    AnyElement, App, ClipboardItem, InteractiveElement, IntoElement, ParentElement, Styled, Window,
    div, px,
};

use dilla_desktop_ui::a11y::paragraph;
use dilla_desktop_ui::components::button::{Button, ButtonSize};
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::SettingsRow;
use dilla_desktop_ui::components::tag::{SettingsTag, TagTone};
use dilla_desktop_ui::text::{MONO_ADVANCE, line, line_height};
use dilla_desktop_ui::tokens::{color, font, text};

use crate::screens::user_settings::about::copied_flag;
use crate::slots::SlotCx;
use crate::strings::{t, tf};
use crate::{format, tracked_box, tracked_focus};

/// The error codes shown: the last 20 (Diagnostics.tsx `slice(-20)`).
const SHOWN_ERRORS: usize = 20;
/// The routes shown: at most five (Diagnostics.tsx `slice(0, 5)`).
const SHOWN_ROUTES: usize = 5;

/// The table cells' horizontal padding in px (`.dw-diagnostics-routes__table` `padding: 10px 16px`, the `px_4` of a cell).
const CELL_PAD_X: f32 = 16.0;

/// One fact row: its automation id, the `strings.rs` key of its label and its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub id: &'static str,
    pub label: &'static str,
    pub value: String,
}

/// `data.connection` as the web prints it: the raw status word.
fn connection_word(status: ConnectionStatus) -> &'static str {
    match status {
        ConnectionStatus::Offline => "offline",
        ConnectionStatus::Connecting => "connecting",
        ConnectionStatus::Online => "online",
    }
}

/// The four facts in the web's order: connection, generation, instance, devices. A generation not known yet is empty, as
/// the web's `{data.generation}` is; the instance and the device count fall back to the unknown dash.
pub fn facts(state: &AppState) -> Vec<Fact> {
    let unknown = || t("shell.status.unknown").to_owned();
    vec![
        Fact {
            id: "diag-connection",
            label: "diagnostics.connection",
            value: connection_word(state.connection.status).to_owned(),
        },
        Fact {
            id: "diag-generation",
            label: "diagnostics.generation",
            value: state
                .connection
                .generation
                .map_or_else(String::new, |g| g.to_string()),
        },
        Fact {
            id: "diag-instance",
            label: "diagnostics.instance",
            value: state
                .diagnostics
                .instance_name
                .clone()
                .unwrap_or_else(unknown),
        },
        Fact {
            id: "diag-devices",
            label: "diagnostics.devices",
            value: state
                .diagnostics
                .devices
                .map_or_else(unknown, |n| n.to_string()),
        },
    ]
}

/// The key packages value: the count (a dash while unknown), then when a publish was last tried and the code it failed
/// with; nothing is shown for what is not known. Joined by ` · `.
///
/// PLACEHOLDER SOURCE: the status is [`dilla_client::state::diagnostics::KeyPackageStatus`] in the diagnostics slice,
/// which stays empty until Task 2's key package maintenance (`Client::key_packages`) reports into
/// `Diagnostics::set_key_packages`. This function is the one place the screen reads it.
pub fn key_packages_value(state: &AppState) -> String {
    let status = &state.diagnostics.key_packages;
    let mut parts = vec![
        status
            .count
            .map_or_else(|| t("shell.status.unknown").to_owned(), |n| n.to_string()),
    ];
    if let Some(at) = status.last_attempt_ms {
        parts.push(format::clock(at));
    }
    if let Some(code) = &status.last_error {
        // Whatever the slice holds, only a stable code is drawn.
        parts.push(stable_code(code).to_owned());
    }
    parts.join(" · ")
}

/// The last 20 codes, oldest first.
pub fn shown_errors(state: &AppState) -> &[ErrorEntry] {
    let errors = &state.diagnostics.errors;
    &errors[errors.len().saturating_sub(SHOWN_ERRORS)..]
}

/// The slowest five routes.
pub fn shown_routes(state: &AppState) -> &[RouteTiming] {
    let routes = &state.diagnostics.slow_routes;
    &routes[..routes.len().min(SHOWN_ROUTES)]
}

fn value(text_: impl Into<gpui::SharedString>) -> AnyElement {
    let text_: gpui::SharedString = text_.into();
    paragraph(
        text_.clone(),
        line(text_, text::SM, line_height(text::SM, 1.4), color::FG),
    )
    .into_any_element()
}

/// The localised, sentence-case words of the connection and the tag's tone.
fn connection_tag(status: ConnectionStatus) -> AnyElement {
    let (key, tone) = match status {
        ConnectionStatus::Offline => ("settingsRedesign.diag.state.offline", TagTone::Danger),
        ConnectionStatus::Connecting => ("settingsRedesign.diag.state.connecting", TagTone::Warn),
        ConnectionStatus::Online => ("settingsRedesign.diag.state.online", TagTone::Ok),
    };
    paragraph(
        t(key),
        SettingsTag::new("diag-connection-tag", t(key), tone),
    )
    .into_any_element()
}

/// One table cell: 10px 16px, `selector` the cell's and its text's probes. Numbers sit at the cell's end.
fn cell(text_: String, width: Option<f32>, head: bool, ids: (usize, usize)) -> AnyElement {
    let size = if head { text::XS } else { text::SM };
    let ink = if head { color::FG_2 } else { color::FG };
    let body = line(text_.clone(), size, line_height(size, 1.5), ink);
    let body = if head {
        body.weight(font::WEIGHT_LABEL)
    } else {
        body
    };
    let (row, col) = ids;
    let (cell_id, text_id) = if head {
        (
            format!("diag-head-cell-{col}"),
            format!("diag-head-text-{col}"),
        )
    } else {
        (
            format!("diag-cell-{row}-{col}"),
            format!("diag-text-{row}-{col}"),
        )
    };
    let inner = paragraph(
        text_.clone(),
        div().debug_selector(move || text_id.clone()).child(body),
    );
    let base = div()
        .debug_selector(move || cell_id.clone())
        .px_4()
        .py_2p5();
    match width {
        Some(w) => base
            .flex_none()
            .w(px(w))
            .flex()
            .justify_end()
            .child(inner)
            .into_any_element(),
        None => base.flex_1().min_w_0().child(inner).into_any_element(),
    }
}

/// The slowest-requests table as the rows of a card: a header row, then one row per route, the numbers right-aligned on
/// one line and the route column taking what is left. Column widths are the widest cell of the column (a table's auto
/// layout), from the mono advance.
fn routes_rows(routes: &[RouteTiming]) -> Vec<AnyElement> {
    let ms = |v: u64| tf("diagnostics.slowRoutes.ms", &[("ms", &v.to_string())]);
    let rows: Vec<[String; 4]> = routes
        .iter()
        .map(|r| [r.pattern.clone(), ms(r.p50), ms(r.p95), r.count.to_string()])
        .collect();
    let heads = [
        t("settingsRedesign.diag.col.request"),
        t("settingsRedesign.diag.col.p50"),
        t("settingsRedesign.diag.col.p95"),
        t("settingsRedesign.diag.col.count"),
    ];
    // Widths of the three number columns: the widest of the header and its cells, plus the 16px either side.
    let mut widths = [0.0_f32; 3];
    for (i, width) in widths.iter_mut().enumerate() {
        let head = heads[i + 1].chars().count() as f32 * f32::from(text::XS) * MONO_ADVANCE;
        let cells = rows
            .iter()
            .map(|r| r[i + 1].chars().count() as f32 * f32::from(text::SM) * MONO_ADVANCE)
            .fold(0.0, f32::max);
        *width = head.max(cells) + 2.0 * CELL_PAD_X;
    }
    let width_of = |col: usize| (col > 0).then(|| widths[col - 1]);
    let mut out = vec![
        div()
            .flex()
            .children(
                heads
                    .iter()
                    .enumerate()
                    .map(|(col, h)| cell((*h).to_owned(), width_of(col), true, (0, col))),
            )
            .into_any_element(),
    ];
    for (r, row) in rows.into_iter().enumerate() {
        out.push(
            div()
                .flex()
                .children(
                    row.into_iter()
                        .enumerate()
                        .map(|(col, v)| cell(v, width_of(col), false, (r, col))),
                )
                .into_any_element(),
        );
    }
    out
}

/// The error list as the rows of a card: each code with its time, newest last.
fn errors_rows(errors: &[ErrorEntry]) -> Vec<AnyElement> {
    errors
        .iter()
        .enumerate()
        .map(|(i, e)| {
            // Each row its own id: two errors in the same minute draw the same words.
            div()
                .id(("diag-error", i))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_4()
                .py_2p5()
                .child(paragraph(
                    e.code.clone(),
                    line(
                        e.code.clone(),
                        text::SM,
                        line_height(text::SM, 1.5),
                        color::FG,
                    ),
                ))
                .child(paragraph(
                    format::clock(e.at_ms),
                    line(
                        format::clock(e.at_ms),
                        text::SM,
                        line_height(text::SM, 1.5),
                        color::FG_2,
                    ),
                ))
                .into_any_element()
        })
        .collect()
}

/// The section's content, for the settings host to put in the frame's body.
pub fn render(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> AnyElement {
    // Copy codes keeps its focus handle across frames, so Tab reaches it and the automation build can name it.
    let copy_focus = window
        .use_keyed_state("diag-copy-focus", cx, |_, cx| {
            cx.focus_handle().tab_stop(true)
        })
        .read(cx)
        .clone();
    let flag = copied_flag("diag-copied", window, cx);
    let copied = flag.read(cx).on();
    let state = &ctx.state;

    // Connection: the status as a tag, then what the web showed.
    let mut rows: Vec<AnyElement> = Vec::new();
    for fact in facts(state) {
        let label = match fact.id {
            "diag-devices" => t("settingsRedesign.diag.devices"),
            _ => t(fact.label),
        };
        let row = SettingsRow::new(fact.id, label);
        let row = if fact.id == "diag-connection" {
            row.child(connection_tag(state.connection.status))
        } else {
            row.child(value(fact.value.clone()))
        };
        // Each fact is a search anchor (`settings_index`), its row the reveal target.
        rows.push(crate::screens::settings_reveal::anchored_block(
            fact.id,
            tracked_box(fact.id, row),
        ));
    }
    rows.push(crate::screens::settings_reveal::anchored_block(
        "diag-key-packages",
        tracked_box(
            "diag-keyPackages",
            SettingsRow::new("diag-keyPackages", t("diagnostics.keyPackages"))
                .child(value(key_packages_value(state))),
        ),
    ));
    let connection = SettingsGroup::new(
        "diag-group-connection",
        t("settingsRedesign.diag.group.connection"),
    )
    .card(rows);

    let routes = shown_routes(state);
    let errors = shown_errors(state);
    // Copy codes stays in the heading with no errors too (it copies nothing, as before).
    let copy = copy_text(&state.diagnostics);
    let label = if copied {
        t("settingsRedesign.diag.copied")
    } else {
        t("settingsRedesign.diag.copyCodes")
    };
    let mut errors_group =
        SettingsGroup::new("diag-errors", t("settingsRedesign.diag.group.errors")).right(
            tracked_focus(
                "diag-copy-button",
                &copy_focus,
                Button::new("diag-copy-button-b", label)
                    .size(ButtonSize::SettingsRow)
                    .focus_handle(&copy_focus)
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        flag.update(cx, |c, cx| c.flash(cx));
                    }),
            ),
        );
    errors_group = if errors.is_empty() {
        errors_group.note(t("diagnostics.empty"))
    } else {
        errors_group.card(errors_rows(errors))
    };

    let mut groups = div()
        .flex()
        .flex_col()
        .gap(dilla_desktop_ui::tokens::settings::GROUP_GAP)
        .child(connection);
    if !routes.is_empty() {
        groups = groups.child(
            SettingsGroup::new("diag-slowest", t("settingsRedesign.diag.group.slowest"))
                .card(routes_rows(routes)),
        );
    }
    groups = groups.child(errors_group);
    Section::new(section_head(
        t("settingsRedesign.nav.group.support"),
        t("diagnostics.title"),
        t("settingsRedesign.diag.intro"),
    ))
    .block(groups)
    .into_div()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::diagnostics::KeyPackageStatus;

    fn state() -> AppState {
        let mut s = AppState::default();
        s.connection.status = ConnectionStatus::Online;
        s.connection.generation = Some(4);
        s.diagnostics.instance_name = Some("home".into());
        s.diagnostics.devices = Some(2);
        s
    }

    #[test]
    fn the_four_facts_in_the_webs_order() {
        let f = facts(&state());
        let ids: Vec<_> = f.iter().map(|f| f.id).collect();
        assert_eq!(
            ids,
            [
                "diag-connection",
                "diag-generation",
                "diag-instance",
                "diag-devices"
            ]
        );
        let values: Vec<_> = f.iter().map(|f| f.value.as_str()).collect();
        assert_eq!(values, ["online", "4", "home", "2"]);
    }

    #[test]
    fn unknown_facts_fall_back_like_the_web() {
        let f = facts(&AppState::default());
        assert_eq!(f[0].value, "offline");
        assert_eq!(f[1].value, "");
        assert_eq!(f[2].value, "–");
        assert_eq!(f[3].value, "–");
    }

    #[test]
    fn key_packages_show_only_what_is_known() {
        let mut s = AppState::default();
        assert_eq!(key_packages_value(&s), "–");
        s.diagnostics.key_packages = KeyPackageStatus {
            count: Some(12),
            last_attempt_ms: Some(1_794_481_738_000),
            last_error: Some("E_NETWORK".into()),
        };
        let v = key_packages_value(&s);
        assert!(v.starts_with("12 · "), "{v}");
        assert!(v.ends_with(" · E_NETWORK"), "{v}");
        s.diagnostics.key_packages.last_error = None;
        assert_eq!(key_packages_value(&s).matches(" · ").count(), 1);
    }

    #[test]
    fn a_hostile_last_error_shows_as_unknown() {
        let mut s = AppState::default();
        s.diagnostics.key_packages = KeyPackageStatus {
            count: Some(3),
            last_attempt_ms: None,
            last_error: Some("token=abc123 recovery key".into()),
        };
        let v = key_packages_value(&s);
        assert_eq!(v, "3 · E_UNKNOWN");
        assert!(!v.contains("abc123"));
    }

    #[test]
    fn only_the_last_twenty_codes_and_five_routes_are_shown() {
        let mut s = AppState::default();
        s.diagnostics.errors = (0..25)
            .map(|i| ErrorEntry {
                code: format!("E_{i}"),
                at_ms: i,
            })
            .collect();
        s.diagnostics.slow_routes = (0..8)
            .map(|i| RouteTiming {
                pattern: format!("GET /v1/{i}"),
                p50: 1,
                p95: 2,
                count: 3,
            })
            .collect();
        let shown = shown_errors(&s);
        assert_eq!(shown.len(), 20);
        assert_eq!(shown[0].code, "E_5");
        assert_eq!(shown_routes(&s).len(), 5);
    }
}
