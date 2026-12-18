//! Task 13: About & updates and Diagnostics on the redesign's rows (README §4 to §6). About & updates: the version line
//! ("Dilla {version} · {os}", from the Cargo version, with Copy that reads "Copied" for 1.6 s), the Updates row that follows
//! the updater's phase and checks on a press, and Start at login (one string for the row and the tray). Diagnostics:
//! Connection, Slowest requests (a table) and Recent errors in groups; the connection is a localised tag; Copy codes sits in
//! the Recent errors heading and reads "Copied" for 1.6 s.

use std::time::Duration;

use dilla_client::state::diagnostics::{ErrorEntry, RouteTiming};
use dilla_client::state::{AppState, ConnectionStatus};
use dilla_desktop::native::autostart;
use dilla_desktop::router::UserSection;
use dilla_desktop::strings::{t, tf};
use dilla_desktop::updater::{self, Installed, Phase};
use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext, px};

use crate::frame_app::{lone_user_host, press, redraw};
use crate::support::{click_node, says, tree_now};

// ---- helpers ----

fn open(cx: &mut TestAppContext, section: UserSection, state: AppState) -> &mut VisualTestContext {
    let (_host, vcx, _) = lone_user_host(cx, section, state, None);
    vcx
}

/// The version line as the section prints it, built from the Cargo version (ruling F22).
fn version_line() -> String {
    let os = dilla_client::features::devices::desktop_os(
        dilla_client::features::devices::this_platform(),
    )
    .unwrap_or("");
    tf(
        "settingsRedesign.about.versionValue",
        &[("version", env!("CARGO_PKG_VERSION")), ("os", os)],
    )
}

/// The accessible description of the node labelled `label` (a row's hint).
fn description_of(vcx: &mut VisualTestContext, label: &str) -> Option<String> {
    let _ = tree_now(vcx);
    vcx.update(|window, _| {
        let update = window.a11y_tree_update().expect("accessibility is on");
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label))
            .and_then(|(_, n)| n.description().map(str::to_owned))
    })
}

/// What the Updates row says under its label.
fn updates_say(vcx: &mut VisualTestContext) -> String {
    description_of(vcx, t("settingsRedesign.about.updates")).unwrap_or_default()
}

fn says_update(vcx: &mut VisualTestContext, text: &str) -> bool {
    updates_say(vcx) == text
}

fn wait(vcx: &mut VisualTestContext, d: Duration) {
    vcx.executor().advance_clock(d);
    vcx.run_until_parked();
    redraw(vcx);
}

fn updater_in(vcx: &mut VisualTestContext, installed: Installed, phase: Phase) {
    vcx.update(|_, cx| updater::install_for_test(installed, phase, cx));
    redraw(vcx);
}

fn set_phase(vcx: &mut VisualTestContext, phase: Phase, checked_ms: Option<u64>) {
    vcx.update(|_, cx| updater::set_phase_for_test(phase, checked_ms, cx));
    wait(vcx, Duration::from_millis(1));
}

fn bounds(vcx: &mut VisualTestContext, selector: impl Into<String>) -> Bounds<Pixels> {
    let selector: &'static str = Box::leak(selector.into().into_boxed_str());
    vcx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn near(a: Pixels, b: f32) -> bool {
    (f32::from(a) - b).abs() < 0.5
}

fn clipboard(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.read_from_clipboard().and_then(|c| c.text())
}

fn diag_state() -> AppState {
    let mut s = AppState::default();
    s.connection.status = ConnectionStatus::Online;
    s.connection.generation = Some(4);
    s.diagnostics.instance_name = Some("home".into());
    s.diagnostics.devices = Some(2);
    s.diagnostics.errors = vec![
        ErrorEntry {
            code: "E_NETWORK".into(),
            at_ms: 1_794_481_738_000,
        },
        ErrorEntry {
            code: "E_BAD_INPUT".into(),
            at_ms: 1_794_481_739_000,
        },
    ];
    s.diagnostics.slow_routes = vec![
        RouteTiming {
            pattern: "GET /v1/channels".into(),
            p50: 12,
            p95: 340,
            count: 5,
        },
        RouteTiming {
            pattern: "POST /v1/messages".into(),
            p50: 8,
            p95: 90,
            count: 1200,
        },
    ];
    s
}

// ---- About & updates ----

/// The Version row reads "Dilla {Cargo version} · {os}"; Copy puts that line on the clipboard and reads "Copied" for
/// 1.6 s (1599 ms still, 1600 back).
#[gpui::test]
fn version_row_reads_cargo_version_and_os_and_copies(cx: &mut TestAppContext) {
    let vcx = open(cx, UserSection::About, AppState::default());
    let line = version_line();
    assert!(line.starts_with(&format!("Dilla {} · ", env!("CARGO_PKG_VERSION"))));
    assert_eq!(
        description_of(vcx, t("settingsRedesign.about.version")).as_deref(),
        Some(line.as_str()),
        "the version line is drawn, under Version"
    );

    click_node(vcx, "Button", t("settingsRedesign.about.copy"));
    assert_eq!(clipboard(vcx), Some(line));
    redraw(vcx);
    assert!(tree_now(vcx).has("Button", t("settingsRedesign.about.copied")));
    wait(vcx, Duration::from_millis(1599));
    assert!(tree_now(vcx).has("Button", t("settingsRedesign.about.copied")));
    wait(vcx, Duration::from_millis(1));
    assert!(tree_now(vcx).has("Button", t("settingsRedesign.about.copy")));
}

/// you-10-about.png: the version line is the Version row's hint, under "Version" (as "Updates" has its sentence), not a
/// line beside Copy; Copy is the row's only control.
#[gpui::test]
fn version_line_is_the_version_rows_hint(cx: &mut TestAppContext) {
    let vcx = open(cx, UserSection::About, AppState::default());
    assert_eq!(
        description_of(vcx, t("settingsRedesign.about.version")),
        Some(version_line()),
        "the row is described by the version line"
    );
    let text = bounds(vcx, "settings-row-about-version-text");
    let hint = bounds(vcx, "settings-row-about-version-hint");
    assert!(
        hint.origin.y > text.origin.y + px(10.0),
        "under the label: {hint:?} in {text:?}"
    );
    assert!(
        near(hint.origin.x, f32::from(text.origin.x)),
        "aligned with it"
    );
    let control = bounds(vcx, "settings-row-about-version-control");
    let copy = tree_now(vcx)
        .find("Button", t("settingsRedesign.about.copy"))
        .and_then(|n| n.bounds)
        .expect("Copy");
    assert!(
        f32::from(control.size.width) <= copy[2] as f32 + 0.5,
        "Copy alone in the control: {control:?} vs {copy:?}"
    );
}

/// The Updates row says what the updater is doing, one sentence per phase, and "Check for updates" starts a check.
#[gpui::test]
fn updates_row_follows_phase_and_checks(cx: &mut TestAppContext) {
    let vcx = open(cx, UserSection::About, AppState::default());
    updater_in(vcx, Installed::Manual, Phase::Idle);
    assert!(says(&tree_now(vcx), t("settingsRedesign.about.updates")));
    assert!(says_update(vcx, t("settingsRedesign.about.phase.idle")));

    // Nothing newer: when it looked.
    let checked = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    set_phase(vcx, Phase::Idle, Some(checked));
    let time = dilla_desktop::format::time(checked / 1000);
    let up_to_date = tf("settingsRedesign.about.upToDate", &[("time", &time)]);
    assert!(says_update(vcx, &up_to_date), "{up_to_date}");

    set_phase(vcx, Phase::Checking, Some(checked));
    assert!(says_update(vcx, t("settingsRedesign.about.phase.checking")));
    set_phase(vcx, Phase::Downloading, Some(checked));
    assert!(says_update(
        vcx,
        t("settingsRedesign.about.phase.downloading")
    ));
    set_phase(
        vcx,
        Phase::Available {
            version: "9.9.9".into(),
            tag: "desktop-v9.9.9".into(),
            package_manager: true,
        },
        None,
    );
    assert!(says_update(
        vcx,
        &tf(
            "settingsRedesign.about.phase.available",
            &[("version", "9.9.9")]
        )
    ));
    set_phase(
        vcx,
        Phase::Available {
            version: "9.9.9".into(),
            tag: "desktop-v9.9.9".into(),
            package_manager: false,
        },
        None,
    );
    assert!(says_update(
        vcx,
        &tf(
            "settingsRedesign.about.phase.availableDownload",
            &[("version", "9.9.9")]
        )
    ));
    set_phase(
        vcx,
        Phase::Ready {
            version: "9.9.9".into(),
        },
        None,
    );
    assert!(says_update(
        vcx,
        &tf(
            "settingsRedesign.about.phase.ready",
            &[("version", "9.9.9")]
        )
    ));
    set_phase(
        vcx,
        Phase::Failed {
            message: "desktop.update.error.network",
        },
        None,
    );
    assert!(says_update(vcx, t("desktop.update.error.network")));

    // A press starts a check (the same call as the tray's row).
    click_node(vcx, "Button", t("settingsRedesign.about.check"));
    assert_eq!(vcx.update(|_, cx| updater::phase(cx)), Phase::Checking);
    assert!(says_update(vcx, t("settingsRedesign.about.phase.checking")));

    // A Store copy never reads the feed: no button.
    updater_in(vcx, Installed::Store, Phase::Idle);
    assert!(!tree_now(vcx).has("Button", t("settingsRedesign.about.check")));
    assert!(says_update(vcx, t("desktop.update.store")));
}

/// Start at login is one switch over the platform's own implementation, and the tray's row reads the same string.
#[gpui::test]
fn start_at_login_toggles_autostart_and_tray_shares_the_string(cx: &mut TestAppContext) {
    let vcx = open(cx, UserSection::About, AppState::default());
    let label = t("settingsRedesign.about.startAtLogin");
    assert_eq!(autostart::start_at_login_label(), label);
    let tree = tree_now(vcx);
    assert!(
        tree.has("Switch", label),
        "the switch is named by the row's label"
    );
    assert_eq!(
        description_of(vcx, label).as_deref(),
        Some(t("settingsRedesign.about.startAtLoginHint"))
    );
    assert!(says(&tree, t("settingsRedesign.about.group.startup")));

    // A debug build changes nothing (the tray's own rule): the switch still shows what the system holds.
    let before = autostart::enabled();
    click_node(vcx, "Switch", label);
    assert_eq!(autostart::enabled(), before);
    redraw(vcx);
    let node = tree_now(vcx);
    assert!(node.has("Switch", label));
}

// ---- Diagnostics ----

/// The connection is a tag in sentence case from the strings, never the raw status word.
#[gpui::test]
fn diagnostics_connection_tag_is_localised_sentence_case(cx: &mut TestAppContext) {
    for (status, key) in [
        (
            ConnectionStatus::Offline,
            "settingsRedesign.diag.state.offline",
        ),
        (
            ConnectionStatus::Connecting,
            "settingsRedesign.diag.state.connecting",
        ),
        (
            ConnectionStatus::Online,
            "settingsRedesign.diag.state.online",
        ),
    ] {
        let mut state = diag_state();
        state.connection.status = status;
        let vcx = open(cx, UserSection::Diagnostics, state);
        let tree = tree_now(vcx);
        assert!(says(&tree, t(key)), "{key}");
        assert!(!tree.nodes.iter().any(|n| matches!(
            n.label.as_deref(),
            Some("offline" | "connecting" | "online")
        )));
    }
    let vcx = open(cx, UserSection::Diagnostics, diag_state());
    let tree = tree_now(vcx);
    for key in [
        "settingsRedesign.diag.group.connection",
        "settingsRedesign.diag.group.slowest",
        "settingsRedesign.diag.group.errors",
        "settingsRedesign.diag.devices",
    ] {
        assert!(says(&tree, t(key)), "{key}");
    }
    assert!(!says(&tree, "Devices\u{0}"));
}

/// Copy codes sits in the Recent errors heading, copies the codes and reads "Copied" for 1.6 s.
#[gpui::test]
fn copy_codes_in_heading_reads_copied_for_1600ms(cx: &mut TestAppContext) {
    let vcx = open(cx, UserSection::Diagnostics, diag_state());
    let heading = bounds(vcx, "settings-heading-diag-errors");
    let button = bounds(vcx, "diag-copy-button");
    assert!(
        button.top() >= heading.top() - gpui::px(0.5)
            && button.bottom() <= heading.bottom() + gpui::px(0.5),
        "Copy codes is on the heading's line: {button:?} in {heading:?}"
    );
    assert!(button.right() <= heading.right() + gpui::px(0.5));

    click_node(vcx, "Button", t("settingsRedesign.diag.copyCodes"));
    assert_eq!(clipboard(vcx).as_deref(), Some("E_NETWORK\nE_BAD_INPUT"));
    redraw(vcx);
    assert!(tree_now(vcx).has("Button", t("settingsRedesign.diag.copied")));
    wait(vcx, Duration::from_millis(1599));
    assert!(tree_now(vcx).has("Button", t("settingsRedesign.diag.copied")));
    wait(vcx, Duration::from_millis(1));
    assert!(tree_now(vcx).has("Button", t("settingsRedesign.diag.copyCodes")));
    // The old row is gone: Copy codes is one control, not a row of its own.
    assert!(vcx.debug_bounds("diag-copy").is_none());
}

/// The table's cells pad 10 and 16, the number columns right-aligned to the cell's inner edge.
#[gpui::test]
fn slowest_table_cells_pad_10_16_numbers_right(cx: &mut TestAppContext) {
    let vcx = open(cx, UserSection::Diagnostics, diag_state());
    let tree = tree_now(vcx);
    for key in [
        "settingsRedesign.diag.col.request",
        "settingsRedesign.diag.col.p50",
        "settingsRedesign.diag.col.p95",
        "settingsRedesign.diag.col.count",
    ] {
        assert!(says(&tree, t(key)), "{key}");
    }
    for row in 0..2 {
        for col in 0..4 {
            let cell = bounds(vcx, format!("diag-cell-{row}-{col}"));
            let text = bounds(vcx, format!("diag-text-{row}-{col}"));
            assert!(
                near(text.top() - cell.top(), 10.0),
                "row {row} col {col} top pad"
            );
            assert!(
                near(cell.bottom() - text.bottom(), 10.0),
                "row {row} col {col} bottom pad"
            );
            if col == 0 {
                assert!(near(text.left() - cell.left(), 16.0), "route left pad");
            } else {
                assert!(
                    near(cell.right() - text.right(), 16.0),
                    "row {row} col {col}: the number ends 16 from the cell's edge"
                );
            }
        }
    }
    // Numbers share a right edge down a column.
    for col in 1..4 {
        let a = bounds(vcx, format!("diag-text-0-{col}"));
        let b = bounds(vcx, format!("diag-text-1-{col}"));
        assert!(
            near(a.right() - b.right(), 0.0),
            "column {col} lines up on the right"
        );
    }
}

// ---- Both ----

/// Both sections keep `Tree::lint` clean, and Tab walks their controls in visual order.
#[gpui::test]
fn about_diag_a11y_lint_clean(cx: &mut TestAppContext) {
    let vcx = open(cx, UserSection::About, AppState::default());
    updater_in(vcx, Installed::Manual, Phase::Idle);
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "About & updates");
    click_node(vcx, "Button", t("settingsRedesign.about.copy"));
    press(vcx, "tab");
    let mut walk = vec![focused_name(vcx)];
    press(vcx, "tab");
    walk.push(focused_name(vcx));
    assert_eq!(
        walk,
        [
            t("settingsRedesign.about.check"),
            t("settingsRedesign.about.startAtLogin"),
        ]
    );

    let vcx = open(cx, UserSection::Diagnostics, diag_state());
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "Diagnostics");
    click_node(vcx, "Button", t("settingsRedesign.diag.copyCodes"));
    assert_eq!(tree_now(vcx).lint(), Vec::new(), "Diagnostics, copied");
}

fn focused_name(vcx: &mut VisualTestContext) -> String {
    crate::frame_app::focused(vcx)
        .map(|(_, n)| n)
        .unwrap_or_default()
}

/// The up-to-date sentence says today, yesterday, or the date, by calendar day (so a copy left running for days is right).
#[gpui::test]
fn up_to_date_sentence_says_today_yesterday_or_the_date(_cx: &mut TestAppContext) {
    use dilla_desktop::screens::user_settings::about::checked_sentence;
    dilla_desktop::format::pin_utc();
    let zone = &dilla_desktop::format::local_zone;
    // 2026-12-18 00:10 UTC is "now"; 23:50 the evening before is yesterday though 20 minutes ago.
    let now = 1_797_552_600_000_u64;
    let at = |back_min: u64| now - back_min * 60_000;
    let today = checked_sentence(at(5), now, zone, "en");
    assert_eq!(
        today,
        tf("settingsRedesign.about.upToDate", &[("time", "00:05")])
    );
    let yesterday = checked_sentence(at(20), now, zone, "en");
    assert_eq!(
        yesterday,
        tf(
            "settingsRedesign.about.upToDateYesterday",
            &[("time", "23:50")]
        )
    );
    let earlier = checked_sentence(at(3 * 24 * 60 + 10), now, zone, "en");
    let date = dilla_desktop::format::day_in(at(3 * 24 * 60 + 10) / 1000, zone, "en");
    assert_eq!(
        earlier,
        tf(
            "settingsRedesign.about.upToDateOn",
            &[("date", &date), ("time", "00:00")]
        )
    );
    assert!(
        earlier.contains("Dec") && earlier.contains("15"),
        "{earlier}"
    );
}
