//! Task 6: search inside the settings frame (README §8). The field searches both audiences at once (the person's own
//! sections and the open server's allowed ones); while it has text the results replace the nav under a count heading;
//! Enter opens a result at its row (scrolled into view, its control focused, ringed for 1.2 s unless motion is reduced),
//! through the dirty-draft guard; Escape clears, then closes; nothing typed finds a value or a secret.

use std::sync::Mutex;
use std::time::Duration;

use dilla_client::state::roles::CommunityAccess;
use dilla_client::state::{AppState, Community, Member, UserId};
use dilla_desktop::router::{Route, ServerSection, UserSection};
use dilla_desktop::screens::search::settings_index::{
    Access, FRAME_CAP, Section, search, search_all,
};
use dilla_desktop::screens::settings_host::{self, UserSettingsHost};
use dilla_desktop::screens::settings_reveal::{self, RING};
use dilla_desktop::strings::t;
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext};

use crate::frame_app::{
    click_selector, ctrl_comma, field_centre, focused, lone_server_view, lone_user_host, nav_links,
    press, redraw, screen, server_view, server_with, shell_app, type_into, user_host,
};
use crate::support::{COMMUNITY, click_node, says, tree_now};

// ---- helpers ----

fn placeholder() -> &'static str {
    t("settingsRedesign.search.placeholder")
}

/// Types `query` into the frame's search field (clicked first).
fn search_for(vcx: &mut VisualTestContext, query: &str) {
    type_into(vcx, placeholder(), query);
}

/// Escape in the field until it is empty (one Escape clears it), then types `query`.
fn search_again(vcx: &mut VisualTestContext, query: &str) {
    let (x, y) = field_centre(vcx, placeholder());
    vcx.simulate_click(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    press(vcx, "escape");
    vcx.simulate_input(query);
    vcx.run_until_parked();
}

fn everything() -> Access {
    Access {
        loaded: true,
        manage_community: true,
        manage_channels: true,
        manage_roles: true,
        create_invite: true,
        ban_members: true,
        view_audit_log: true,
    }
}

fn bounds(vcx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// Draws a few frames: a reveal scrolls on one and focuses after the next.
fn settle(vcx: &mut VisualTestContext) {
    for _ in 0..6 {
        redraw(vcx);
    }
}

/// The focused node's bounds (x, y, w, h).
fn focused_bounds(vcx: &mut VisualTestContext) -> [f64; 4] {
    let tree = tree_now(vcx);
    tree.focused()
        .and_then(|n| n.bounds)
        .expect("something has the focus")
}

fn inside(inner: [f64; 4], outer: Bounds<Pixels>) -> bool {
    let (x, y) = (inner[0] + inner[2] / 2.0, inner[1] + inner[3] / 2.0);
    let (l, t_, r, b) = (
        f64::from(f32::from(outer.left())),
        f64::from(f32::from(outer.top())),
        f64::from(f32::from(outer.right())),
        f64::from(f32::from(outer.bottom())),
    );
    x >= l && x <= r && y >= t_ && y <= b
}

/// Whether `b` is in view in the window: whole, or (taller than the window) from its top.
fn in_window(vcx: &mut VisualTestContext, b: Bounds<Pixels>) -> bool {
    let height = vcx.update(|window, _| window.viewport_size().height);
    b.top() >= gpui::px(0.0) && (b.bottom() <= height || b.size.height > height && b.top() < height)
}

/// The You host alone, on Profile, in a short window (so the Appearance rows sit below the fold).
fn short_user_host(cx: &mut TestAppContext) -> (Entity<UserSettingsHost>, &mut VisualTestContext) {
    let (host, vcx, _) = lone_user_host(cx, UserSection::Profile, AppState::default(), None);
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(260.0)));
    vcx.run_until_parked();
    (host, vcx)
}

fn window_id(vcx: &mut VisualTestContext) -> gpui::WindowId {
    vcx.update(|window, _| window.window_handle().window_id())
}

// ---- results ----

/// README §8: typing replaces the nav with the results under a count heading; each result is its label over its
/// breadcrumb. "voi" finds Voice & audio first; a row whose own words do not hold "voi" (Release delay, Corner) is not
/// listed for its breadcrumb alone: the section stands for it (Task 21 review).
#[gpui::test]
fn typing_replaces_the_list_with_results_and_count(cx: &mut TestAppContext) {
    let (host, vcx, _) = lone_user_host(cx, UserSection::Profile, AppState::default(), None);
    assert!(nav_links(vcx).contains(&"Profile".to_owned()));
    search_for(vcx, "voi");
    let results = host.read_with(vcx, |h, _| h.search_results());
    let labels: Vec<&str> = results.iter().map(|f| f.label.as_str()).collect();
    assert_eq!(labels.first(), Some(&"Voice & audio"), "{labels:?}");
    assert!(results[0].anchor.is_none(), "the section itself");
    for breadcrumb_only in [
        "Release delay",
        "Corner",
        "Input device",
        "Noise suppression",
    ] {
        assert!(
            !labels.contains(&breadcrumb_only),
            "{breadcrumb_only}: {labels:?}"
        );
    }
    assert!(labels.len() > 1 && labels.len() < 12, "{labels:?}");
    // The nav lists the results instead of the sections, under the count.
    assert_eq!(nav_links(vcx), labels);
    // The heading as drawn (the frame's text, read back from the painted lines inside it): the count, in capitals.
    dilla_desktop_ui::text::set_hooks(dilla_desktop_ui::text::Hooks {
        report: Some(dilla_desktop::automation::text_probe),
        ..Default::default()
    });
    redraw(vcx);
    let heading = bounds(vcx, "nav-results-heading");
    let drawn: Vec<String> = dilla_desktop::automation::text_lines(window_id(vcx))
        .into_iter()
        .filter(|l| heading.contains(&l.bounds.center()))
        .map(|l| l.text)
        .filter(|t| !t.trim().is_empty())
        .collect();
    assert_eq!(
        drawn.join(" "),
        settings_host::count_heading(results.len()).to_uppercase(),
        "the drawn heading"
    );
    assert_eq!(
        drawn.join(" "),
        format!("{} RESULTS", results.len()),
        "the drawn count"
    );
    assert_eq!(settings_host::count_heading(3), "3 results");
    assert_eq!(settings_host::count_heading(1), "1 result");
    for f in &results {
        let id = settings_host::result_id(f);
        let label = vcx
            .debug_bounds(Box::leak(format!("nav-result-label-{id}").into_boxed_str()))
            .expect("a label line");
        let crumb = vcx
            .debug_bounds(Box::leak(format!("nav-result-crumb-{id}").into_boxed_str()))
            .expect("a breadcrumb line");
        assert!(label.bottom() <= crumb.top() + gpui::px(0.5), "{id}");
    }
}

/// Task 21 review: a row whose own words hold one term and its breadcrumb the other is found ("voice call" finds Call
/// sounds); the index's own tests hold the server's "Leave voice when idle" under "voi".
#[gpui::test]
fn a_rows_own_words_rank_it_and_breadcrumbs_only_complete_a_query(cx: &mut TestAppContext) {
    let (host, vcx, _) = lone_user_host(cx, UserSection::Profile, AppState::default(), None);
    search_for(vcx, "voice call");
    let found = host.read_with(vcx, |h, _| h.search_results());
    assert!(
        found.iter().any(|f| f.label == t("settings.sound.voice")),
        "{found:?}"
    );
}

/// README §8: both audiences from either side: from You, "roles" finds "{server} / Roles"; from the server, "profile"
/// finds "You / Profile".
#[gpui::test]
fn search_covers_both_audiences_from_either_side(cx: &mut TestAppContext) {
    let (app, vcx) = shell_app(cx);
    ctrl_comma(vcx);
    search_for(vcx, "roles");
    let found = user_host(&app, vcx).read_with(vcx, |h, _| h.search_results());
    assert!(
        found
            .iter()
            .any(|f| f.label == "Roles" && f.breadcrumb == "Midgard Crew / Roles"),
        "{found:?}"
    );
    assert!(nav_links(vcx).contains(&"Roles".to_owned()));

    press(vcx, "escape");
    press(vcx, "escape");
    assert_eq!(screen(&app, vcx), "shell");
    click_selector(vcx, "server-settings-open");
    click_selector(vcx, "menu-item-settings");
    search_for(vcx, "profile");
    let found = server_view(&app, vcx).read_with(vcx, |v, _| v.search_results());
    assert!(
        found
            .iter()
            .any(|f| f.label == "Profile" && f.breadcrumb == "You / Profile"),
        "{found:?}"
    );
    // Opening it goes to the person's own settings.
    press(vcx, "enter");
    assert_eq!(screen(&app, vcx), "settings");
    assert_eq!(
        user_host(&app, vcx).read_with(vcx, |h, _| h.section()),
        UserSection::Profile
    );
}

/// Review focus 3: a server's results follow the person's access there: a member finds no Bans, and finds Members.
#[gpui::test]
fn server_results_follow_access(cx: &mut TestAppContext) {
    let member = CommunityAccess {
        loaded: true,
        ..CommunityAccess::default()
    };
    let (view, vcx, _) = lone_server_view(
        cx,
        COMMUNITY,
        Some(ServerSection::Members),
        server_with(member),
    );
    search_for(vcx, "bans");
    assert!(view.read_with(vcx, |v, _| v.search_results()).is_empty());
    assert!(vcx.debug_bounds("settings-search-empty").is_some());
    search_again(vcx, "members");
    let found = view.read_with(vcx, |v, _| v.search_results());
    assert!(
        found
            .iter()
            .any(|f| f.section == Section::Server(ServerSection::Members)
                && f.breadcrumb == "Midgard / Members"),
        "{found:?}"
    );
    assert!(
        !found
            .iter()
            .any(|f| f.section == Section::Server(ServerSection::Bans))
    );
}

/// README §8: at most 12 results in the frame; the palette's Settings group keeps its 8, from the same search.
#[gpui::test]
fn results_cap_at_12_and_palette_at_8(cx: &mut TestAppContext) {
    let query = "s";
    let all = search(false, query, &everything()).len() + search(true, query, &everything()).len();
    assert!(all > FRAME_CAP, "\"{query}\" finds more than 12 ({all})");
    assert_eq!(
        search_all(query, Some(("Midgard Crew", &everything())), false).len(),
        FRAME_CAP
    );

    let (app, vcx) = shell_app(cx);
    ctrl_comma(vcx);
    search_for(vcx, query);
    assert_eq!(
        user_host(&app, vcx)
            .read_with(vcx, |h, _| h.search_results())
            .len(),
        FRAME_CAP
    );
    assert_eq!(nav_links(vcx).len(), FRAME_CAP);
    press(vcx, "escape");
    press(vcx, "escape");

    // The palette over the shell: its Settings rows are the frame's first eight.
    let wid = window_id(vcx);
    vcx.update(|_, cx| dilla_desktop::screens::search::request_open_with(wid, query.into(), cx));
    vcx.run_until_parked();
    let rows = vcx.update(|window, cx| {
        dilla_desktop::screens::search::inspect(window, cx).map_or_else(Vec::new, |s| s.rows)
    });
    let settings: Vec<_> = rows
        .iter()
        .filter(|(_, sub)| {
            sub.as_deref()
                .is_some_and(|s| s.starts_with("You / ") || s.starts_with("Midgard Crew / "))
        })
        .collect();
    assert_eq!(settings.len(), 8, "{rows:?}");
    let first8: Vec<_> = search_all(query, Some(("Midgard Crew", &everything())), false)
        .into_iter()
        .take(8)
        .map(|f| (f.label, Some(f.breadcrumb)))
        .collect();
    let shown: Vec<_> = settings.into_iter().cloned().collect();
    assert_eq!(shown, first8);
}

/// README §8 (C4): every term matches at a word's start: "ound" finds nothing, "sou" finds Call sounds.
#[gpui::test]
fn word_start_only(cx: &mut TestAppContext) {
    assert!(search_all("ound", Some(("Midgard", &everything())), false).is_empty());
    assert!(
        search_all("sou", None, false)
            .iter()
            .any(|f| f.label == "Call sounds")
    );
    let (host, vcx, _) = lone_user_host(cx, UserSection::Profile, AppState::default(), None);
    search_for(vcx, "ound");
    assert!(host.read_with(vcx, |h, _| h.search_results()).is_empty());
    search_again(vcx, "sou");
    assert!(nav_links(vcx).contains(&"Call sounds".to_owned()));
}

// ---- opening a result ----

/// README §8: Enter opens the first result's section, scrolls its row into view, focuses its control and rings it for
/// 1.2 s.
#[gpui::test]
fn enter_opens_scrolls_focuses_and_rings_for_1200ms(cx: &mut TestAppContext) {
    let (host, vcx) = short_user_host(cx);
    // The ring is for motion that is not reduced.
    vcx.update(|_, cx| cx.set_reduce_motion(false));
    settle(vcx);
    search_for(vcx, "reduced motion");
    let first = host.read_with(vcx, |h, _| h.search_results())[0].clone();
    assert_eq!(first.anchor, Some("appearance-motion"));
    press(vcx, "enter");
    settle(vcx);
    assert_eq!(
        host.read_with(vcx, |h, _| h.section()),
        UserSection::Appearance
    );
    let row = bounds(vcx, "settings-row-appearance-motion-row");
    assert!(
        in_window(vcx, row),
        "the row is scrolled into view: {row:?}"
    );
    assert!(
        inside(focused_bounds(vcx), row),
        "its control has the focus: {:?}",
        focused(vcx)
    );
    assert!(
        vcx.debug_bounds("settings-row-appearance-motion-row-ring")
            .is_some(),
        "it rings"
    );
    let wid = window_id(vcx);
    vcx.executor()
        .advance_clock(RING - Duration::from_millis(100));
    settle(vcx);
    assert!(
        vcx.debug_bounds("settings-row-appearance-motion-row-ring")
            .is_some(),
        "still ringing at 1.1 s"
    );
    vcx.executor().advance_clock(Duration::from_millis(100));
    settle(vcx);
    assert!(
        vcx.debug_bounds("settings-row-appearance-motion-row-ring")
            .is_none(),
        "the ring is gone at 1.2 s"
    );
    assert_eq!(vcx.update(|_, cx| settings_reveal::pending(wid, cx)), None);
}

/// README §8: under reduced motion a result only scrolls and focuses: no ring.
#[gpui::test]
fn reduced_motion_focuses_without_ring(cx: &mut TestAppContext) {
    let (host, vcx) = short_user_host(cx);
    search_for(vcx, "reduced motion");
    press(vcx, "enter");
    settle(vcx);
    assert_eq!(
        host.read_with(vcx, |h, _| h.section()),
        UserSection::Appearance
    );
    let row = bounds(vcx, "settings-row-appearance-motion-row");
    assert!(
        in_window(vcx, row),
        "the row is scrolled into view: {row:?}"
    );
    assert!(
        inside(focused_bounds(vcx), row),
        "its control has the focus"
    );
    assert!(
        vcx.debug_bounds("settings-row-appearance-motion-row-ring")
            .is_none(),
        "no ring"
    );
}

/// Review focus 1: Enter on a result while a section holds a draft asks first; Keep editing leaves the section, the
/// draft and the focus (the search field); Discard opens the result.
#[gpui::test]
fn enter_on_a_result_with_a_dirty_draft_asks_first(cx: &mut TestAppContext) {
    let (app, vcx) = shell_app(cx);
    ctrl_comma(vcx);
    type_into(vcx, t("profile.display.label"), " draft");
    let host = user_host(&app, vcx);
    let ws = host.read_with(vcx, |h, _| h.workspace());
    search_for(vcx, "reduced motion");
    let before = focused(vcx);
    assert_eq!(before.as_ref().map(|f| f.1.as_str()), Some(placeholder()));
    press(vcx, "enter");
    let prompt = ws.borrow().prompt().expect("the prompt opens");
    assert_eq!(prompt.title, "Discard unsaved changes?");
    assert_eq!(
        host.read_with(vcx, |h, _| h.section()),
        UserSection::Profile
    );
    click_node(vcx, "Button", "Keep editing");
    assert_eq!(
        host.read_with(vcx, |h, _| h.section()),
        UserSection::Profile
    );
    assert!(
        ws.borrow().flags().is_some_and(|f| f.dirty),
        "the draft stays"
    );
    assert_eq!(
        focused(vcx),
        before,
        "the focus is back in the search field"
    );
    press(vcx, "enter");
    click_node(vcx, "Button", "Discard changes");
    assert_eq!(
        host.read_with(vcx, |h, _| h.section()),
        UserSection::Appearance
    );
}

/// The controller's deep-link ruling: a route that carries an anchor opens its section at that group, the way a search
/// result does (`/settings/sync` is Devices & sync at its Sync group; `…/settings/gifs`, `welcome` and `joinRoles` too).
#[gpui::test]
fn a_deep_link_scrolls_to_its_group(cx: &mut TestAppContext) {
    let (app, vcx) = shell_app(cx);
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(300.0)));
    vcx.run_until_parked();
    let (route, anchor) = Route::parse_with_anchor("/settings/sync");
    assert_eq!(anchor, Some("sync"));
    app.update_in(vcx, |a, window, cx| {
        a.open_route_at(&route, anchor, window, cx)
    });
    settle(vcx);
    assert_eq!(
        user_host(&app, vcx).read_with(vcx, |h, _| h.section()),
        UserSection::Devices
    );
    let group = bounds(vcx, "settings-anchor-sync");
    assert!(
        in_window(vcx, group),
        "the Sync group is in view: {group:?}"
    );
    assert!(
        inside(focused_bounds(vcx), group),
        "the focus is in the Sync group: {:?}",
        focused(vcx)
    );
    press(vcx, "escape");
    assert_eq!(screen(&app, vcx), "shell");

    // A server's merged sections, from the shell (Ada owns Midgard Crew).
    click_selector(vcx, "server-settings-open");
    click_selector(vcx, "menu-item-settings");
    let community = server_view(&app, vcx).read_with(vcx, |v, _| v.community());
    let base = Route::ServerSettings {
        community,
        section: Some(ServerSection::Overview),
    }
    .path();
    let base = base.rsplit_once('/').map(|(b, _)| b.to_owned()).unwrap();
    let wid = window_id(vcx);
    for (old, section, anchor, motion) in [
        ("gifs", ServerSection::Emoji, "gifs", false),
        ("welcome", ServerSection::NewMembers, "welcome", false),
        // With motion on, so a group's own ring is drawn (and goes after 1.2 s).
        ("joinRoles", ServerSection::NewMembers, "join-role", true),
    ] {
        vcx.update(|_, cx| cx.set_reduce_motion(!motion));
        let (route, at) = Route::parse_with_anchor(&format!("{base}/{old}"));
        assert_eq!(at, Some(anchor));
        app.update_in(vcx, |a, window, cx| a.open_route_at(&route, at, window, cx));
        vcx.run_until_parked();
        assert_eq!(
            vcx.update(|_, cx| settings_reveal::pending(wid, cx)),
            Some(anchor)
        );
        settle(vcx);
        assert_eq!(
            server_view(&app, vcx).read_with(vcx, |v, _| v.active()),
            Some(section)
        );
        let selector: &'static str =
            Box::leak(format!("settings-anchor-{anchor}").into_boxed_str());
        let group = bounds(vcx, selector);
        assert!(in_window(vcx, group), "{anchor}: in view: {group:?}");
        // The focus is on the group's first control, or on the group itself when it has none enabled (Welcome and Join
        // role without a bot); never on a control outside it.
        let focus_at = tree_now(vcx).focused().and_then(|n| n.bounds);
        assert!(
            focus_at.is_none_or(|b| inside(b, group)),
            "{anchor}: the focus is in the group: {:?}",
            focused(vcx)
        );
        if anchor == "gifs" {
            assert!(focus_at.is_some(), "{anchor}: a control has the focus");
        }
        let ring: &'static str =
            Box::leak(format!("settings-anchor-{anchor}-ring").into_boxed_str());
        assert_eq!(
            vcx.debug_bounds(ring).is_some(),
            motion,
            "{anchor}: ringed only with motion"
        );
        if motion {
            let ring_box = bounds(vcx, ring);
            assert_eq!(ring_box, group, "the ring lies over the group's box");
            vcx.executor().advance_clock(RING);
            settle(vcx);
            assert!(vcx.debug_bounds(ring).is_none(), "the ring goes at 1.2 s");
        }
    }
}

/// Review of Task 6 (Important 2): the one in-app way to `/settings/sync`, the sync prompt's **Turn on sync**
/// (`ShellView::open_sync`, which the prompt's button runs; `user_settings::sync`'s own test clicks it), opens Devices &
/// sync at its Sync group, in view and focused, over the shell.
#[gpui::test]
fn turn_on_sync_opens_devices_at_the_sync_group(cx: &mut TestAppContext) {
    let (app, vcx) = shell_app(cx);
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(300.0)));
    vcx.run_until_parked();
    let shell = app
        .read_with(vcx, |a, _| a.shell())
        .expect("the shell shows");
    shell.update(vcx, |s, cx| s.open_sync(cx));
    vcx.run_until_parked();
    settle(vcx);
    assert_eq!(screen(&app, vcx), "settings");
    assert_eq!(
        user_host(&app, vcx).read_with(vcx, |h, _| h.section()),
        UserSection::Devices
    );
    let group = bounds(vcx, "settings-anchor-sync");
    assert!(
        in_window(vcx, group),
        "the Sync group is in view: {group:?}"
    );
    assert!(
        inside(focused_bounds(vcx), group),
        "the focus is in the Sync group: {:?}",
        focused(vcx)
    );
}

// ---- Escape and the empty state ----

/// README §8: Escape in the field clears it (the nav is back); a second Escape closes the settings, through the guard.
#[gpui::test]
fn escape_clears_then_second_escape_closes_through_the_guard(cx: &mut TestAppContext) {
    let (app, vcx) = shell_app(cx);
    ctrl_comma(vcx);
    type_into(vcx, t("profile.display.label"), " draft");
    let host = user_host(&app, vcx);
    let ws = host.read_with(vcx, |h, _| h.workspace());
    search_for(vcx, "voi");
    assert!(!nav_links(vcx).contains(&"Profile".to_owned()));
    press(vcx, "escape");
    assert_eq!(host.read_with(vcx, |h, _| h.search_query().to_owned()), "");
    assert!(
        nav_links(vcx).contains(&"Profile".to_owned()),
        "the nav is back"
    );
    assert!(
        ws.borrow().prompt().is_none(),
        "the first Escape only clears"
    );
    assert_eq!(screen(&app, vcx), "settings");
    press(vcx, "escape");
    assert!(ws.borrow().prompt().is_some(), "the second asks first");
    click_node(vcx, "Button", "Keep editing");
    assert_eq!(screen(&app, vcx), "settings");
    press(vcx, "escape");
    click_node(vcx, "Button", "Discard changes");
    assert_eq!(screen(&app, vcx), "shell");
}

/// Review of Task 6 (Important 1), README §0: Escape with the focus on a result (not in the field) clears the search and
/// puts the focus back in the field; the settings stay open, and only the next Escape closes them. Both hosts.
#[gpui::test]
fn escape_on_a_result_clears_first(cx: &mut TestAppContext) {
    let (app, vcx) = shell_app(cx);
    for server in [false, true] {
        let (query, first) = if server {
            click_selector(vcx, "server-settings-open");
            click_selector(vcx, "menu-item-settings");
            ("channels", t("workspace.channels"))
        } else {
            ctrl_comma(vcx);
            ("voi", t("settingsRedesign.nav.voiceAudio"))
        };
        search_for(vcx, query);
        let mut tabs = 0;
        while focused(vcx).map(|(_, name)| name).as_deref() != Some(first) {
            assert!(tabs < 6, "Tab reaches the first result: {:?}", focused(vcx));
            press(vcx, "tab");
            tabs += 1;
        }
        assert_eq!(focused(vcx).map(|(role, _)| role).as_deref(), Some("Link"));
        press(vcx, "escape");
        let open = if server {
            "server-settings"
        } else {
            "settings"
        };
        assert_eq!(screen(&app, vcx), open, "server={server}: still open");
        let query_now = if server {
            server_view(&app, vcx).read_with(vcx, |v, _| v.search_query().to_owned())
        } else {
            user_host(&app, vcx).read_with(vcx, |h, _| h.search_query().to_owned())
        };
        assert_eq!(query_now, "", "server={server}: cleared");
        assert_eq!(
            focused(vcx).map(|(_, name)| name).as_deref(),
            Some(placeholder()),
            "server={server}: the focus is back in the field"
        );
        press(vcx, "escape");
        assert_eq!(
            screen(&app, vcx),
            "shell",
            "server={server}: the next Escape closes"
        );
    }
}

/// README §8: nothing found says "No matching settings. Try a setting name, such as notifications or voice." in the
/// nav's place.
#[gpui::test]
fn empty_query_result_shows_the_hint_sentence(cx: &mut TestAppContext) {
    let (host, vcx, _) = lone_user_host(cx, UserSection::Profile, AppState::default(), None);
    search_for(vcx, "zzqx");
    assert!(host.read_with(vcx, |h, _| h.search_results()).is_empty());
    let hint = t("settingsRedesign.search.empty");
    assert_eq!(
        hint,
        "No matching settings. Try a setting name, such as notifications or voice."
    );
    assert!(says(&tree_now(vcx), hint));
    assert!(vcx.debug_bounds("settings-search-empty").is_some());
    assert!(vcx.debug_bounds("nav-results-heading").is_none());
    assert!(
        tree_now(vcx)
            .find("Navigation", t("settings.nav.label"))
            .is_none(),
        "the sentence takes the nav's place"
    );
}

// ---- review focus 2: no values, no secrets ----

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, r: &log::Record<'_>) {
        LOGGED
            .lock()
            .unwrap()
            .push(format!("{} {}", r.target(), r.args()));
    }
    fn flush(&self) {}
}

/// A state that holds the values a search must never find: the person's name, the server's name and the like.
fn secrets_state() -> AppState {
    let mut s = AppState::default();
    let me = UserId([9; 16]);
    s.account.user_id = Some(me);
    s.account.username = "zebracorn".into();
    s.communities.push(Community {
        id: COMMUNITY,
        name: "Quuxville".into(),
        owner: me,
        policy_version: 1,
    });
    s.members.insert(
        COMMUNITY,
        vec![Member {
            user_id: me,
            username: "zebracorn".into(),
            display: "Zebracorn Ulm".into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        }],
    );
    s.roles.access.insert(
        COMMUNITY,
        CommunityAccess {
            loaded: true,
            owner: true,
            administrator: true,
            manage_community: true,
            manage_channels: true,
            manage_roles: true,
            create_invite: true,
            ban_members: true,
            view_audit_log: true,
            ..CommunityAccess::default()
        },
    );
    s
}

/// Review focus 2: the index is static data (labels and keywords from `t()`, sections, anchors). The person's display
/// name, the server's name, a Giphy key, an invite code, a backup code, a recovery key, a device's name and a safety
/// number's first group find nothing, from the index, the frame's field and the palette's Settings group; no log line
/// holds any of them; and the index imports no client, state or preferences.
#[gpui::test]
fn search_finds_no_values_or_secrets(cx: &mut TestAppContext) {
    const SECRETS: [&str; 8] = [
        "Zebracorn Ulm",
        "Quuxville",
        "gk_SECRET_93",
        "inv-7Q2Z",
        "4f3a-9c21",
        // A recovery key in the instance's shape (the onboarding fixture's own is generated at run time).
        "RK7Q-M2PX-9TZC-4HVA",
        "Ulmtop",
        // A safety number's first group.
        "38472",
    ];
    // The log half is live only if this capture is the process's logger: a sentinel proves it is.
    let _ = log::set_logger(&Capture);
    log::set_max_level(log::LevelFilter::Trace);
    log::info!("settings-search-secrets-sentinel");
    assert!(
        LOGGED
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("settings-search-secrets-sentinel")),
        "the capture is the logger, so no log line goes unread"
    );

    for q in SECRETS {
        assert!(
            search_all(q, Some(("Quuxville", &everything())), false).is_empty(),
            "{q}"
        );
        assert!(
            search_all(&q.to_lowercase(), Some(("Quuxville", &everything())), false).is_empty(),
            "{q}"
        );
    }

    let (host, vcx, _) = lone_user_host(cx, UserSection::Profile, secrets_state(), Some(COMMUNITY));
    for (i, q) in SECRETS.iter().enumerate() {
        if i == 0 {
            search_for(vcx, q);
        } else {
            search_again(vcx, q);
        }
        assert!(
            host.read_with(vcx, |h, _| h.search_results()).is_empty(),
            "{q}"
        );
        assert!(vcx.debug_bounds("settings-search-empty").is_some(), "{q}");
    }
    press(vcx, "escape");

    // The palette's Settings group over the shell (its server is Midgard Crew, whose name is a value too).
    let (_app, pvcx) = shell_app(cx);
    let pwid = window_id(pvcx);
    for q in SECRETS.iter().copied().chain(["Midgard Crew"]) {
        pvcx.update(|_, cx| dilla_desktop::screens::search::request_open_with(pwid, q.into(), cx));
        pvcx.run_until_parked();
        let shown = pvcx.update(|window, cx| {
            dilla_desktop::screens::search::inspect(window, cx).map(|s| (s.open, s.rows))
        });
        let (open, rows) = shown.expect("the palette is drawn over the shell");
        assert!(open, "{q}: the palette is open");
        assert!(
            !rows.iter().any(|(_, sub)| sub
                .as_deref()
                .is_some_and(|s| s.starts_with("You / ") || s.starts_with("Midgard Crew / "))),
            "{q}: {rows:?}"
        );
        press(pvcx, "escape");
    }

    let logged = LOGGED.lock().unwrap().clone();
    for q in SECRETS {
        assert!(
            !logged.iter().any(|l| l.contains(q)),
            "a log line holds {q:?}"
        );
    }

    // The index reads no app state, preferences or client.
    let source = include_str!("../../src/screens/search/settings_index.rs");
    for line in source
        .lines()
        .filter(|l| l.trim_start().starts_with("use "))
    {
        for word in ["client", "state", "prefs"] {
            assert!(
                !line.contains(word),
                "settings_index.rs imports {word}: {line}"
            );
        }
    }
}
