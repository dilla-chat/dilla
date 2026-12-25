//! Task 5: both settings hosts on the redesigned frame. Opening (the gear and Ctrl+, open You, the server menu opens
//! that server), the audience switch, the dirty-draft guard in front of every way out, the floating draft bar, the
//! per-row Saved / failed status, the slot sections' guard, a member's nav, the access-changed banner, the
//! return-to-call bar and the identity block's role line.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::state::roles::CommunityAccess;
use dilla_client::state::{AppState, ChannelId, Community, CommunityId, UserId};
use dilla_desktop::app::{AppView, Launch};
use dilla_desktop::edit_state::{Flags, Section};
use dilla_desktop::router::{Route, ServerSection, UserSection};
use dilla_desktop::screens::server_settings::{ServerSettingsView, SettingsEvent as ServerEvent};
use dilla_desktop::screens::settings_host::{
    self, Dest, SettingsEvent, SettingsWorkspace, UserSettingsHost,
};
use dilla_desktop::screens::settings_status;
use dilla_desktop::screens::shell::Clock;
use dilla_desktop::slots::{SectionId, SlotCx};
use dilla_desktop::strings::t;
use dilla_desktop_ui::components::settings::footer::{DraftState, draft_border};
use dilla_desktop_ui::components::settings::row::RowStatus;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::support::{self, COMMUNITY, centre_of, click_node, tree_now};

// ---- helpers ----

/// The shell over the `shell/channel-view` fixture (Ada owns Midgard Crew), in a 1280 x 800 window.
pub(crate) fn shell_app(cx: &mut TestAppContext) -> (Entity<AppView>, &mut VisualTestContext) {
    shell_app_with(cx, |state| state)
}

/// [`shell_app`] with the fixture's state changed by `change` first.
pub(crate) fn shell_app_with(
    cx: &mut TestAppContext,
    change: impl FnOnce(AppState) -> AppState,
) -> (Entity<AppView>, &mut VisualTestContext) {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures/shell/channel-view.json");
    let mut loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect("the shell fixture");
    loaded.state = change(loaded.state);
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
    vcx.run_until_parked();
    (app, vcx)
}

pub(crate) fn ctrl_comma(vcx: &mut VisualTestContext) {
    vcx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-,"
    } else {
        "ctrl-,"
    });
    vcx.run_until_parked();
}

pub(crate) fn click_selector(vcx: &mut VisualTestContext, selector: &'static str) {
    let at = vcx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    vcx.simulate_click(at.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
}

pub(crate) fn screen(app: &Entity<AppView>, vcx: &mut VisualTestContext) -> &'static str {
    app.read_with(vcx, |a, _| a.screen_name())
}

pub(crate) fn user_host(
    app: &Entity<AppView>,
    vcx: &mut VisualTestContext,
) -> Entity<UserSettingsHost> {
    app.read_with(vcx, |a, _| a.settings_host())
        .expect("the user settings show")
        .0
}

pub(crate) fn server_view(
    app: &Entity<AppView>,
    vcx: &mut VisualTestContext,
) -> Entity<ServerSettingsView> {
    app.read_with(vcx, |a, _| a.server_settings())
        .expect("a server's settings show")
        .0
}

/// The audience switch's tabs, as drawn: (name, selected).
fn tabs(vcx: &mut VisualTestContext) -> Vec<(String, bool)> {
    let tree = tree_now(vcx);
    let list = tree
        .find("TabList", t("settingsRedesign.audience.label"))
        .expect("the audience switch is a tablist named \"Whose settings\"");
    list.children
        .iter()
        .filter_map(|id| tree.node(*id))
        .filter(|n| n.role == "Tab")
        .map(|n| {
            (
                n.name().unwrap_or_default().to_owned(),
                n.selected == Some(true),
            )
        })
        .collect()
}

fn click_tab(vcx: &mut VisualTestContext, name: &str) {
    click_node(vcx, "Tab", name);
}

/// The names of the links in the settings nav, in order.
pub(crate) fn nav_links(vcx: &mut VisualTestContext) -> Vec<String> {
    let tree = tree_now(vcx);
    let nav = tree
        .find("Navigation", t("settings.nav.label"))
        .expect("the settings nav");
    let mut out = Vec::new();
    let mut stack: Vec<u64> = nav.children.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let Some(n) = tree.node(id) else { continue };
        if n.role == "Link" {
            out.push(n.name().unwrap_or_default().to_owned());
        }
        stack.extend(n.children.iter().rev().copied());
    }
    out
}

pub(crate) fn focused(vcx: &mut VisualTestContext) -> Option<(String, String)> {
    let tree = tree_now(vcx);
    tree.focused()
        .map(|n| (n.role.clone(), n.name().unwrap_or_default().to_owned()))
}

/// The text field named `label` (a single- or multi-line input).
pub(crate) fn field_centre(vcx: &mut VisualTestContext, label: &str) -> (f32, f32) {
    let tree = tree_now(vcx);
    let node = tree
        .nodes
        .iter()
        .find(|n| {
            matches!(n.role.as_str(), "TextInput" | "MultilineTextInput") && n.name() == Some(label)
        })
        .unwrap_or_else(|| {
            let inputs: Vec<_> = tree
                .nodes
                .iter()
                .filter(|n| n.role.contains("Input"))
                .map(|n| (n.role.clone(), n.name().map(str::to_owned)))
                .collect();
            panic!("no field named {label:?} among {inputs:?}")
        });
    centre_of(node)
}

/// Types `text` at the end of the field named `label` (clicked first, so it has the focus).
pub(crate) fn type_into(vcx: &mut VisualTestContext, label: &str, text: &str) {
    let (x, y) = field_centre(vcx, label);
    vcx.simulate_click(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    vcx.simulate_keystrokes("end");
    vcx.simulate_input(text);
    vcx.run_until_parked();
}

pub(crate) fn press(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_keystrokes(key);
    vcx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).expect("a key"),
    });
    vcx.run_until_parked();
}

/// A section draft a test controls: its saves land (or not) as told, its resets are counted.
struct Draft {
    resets: Rc<RefCell<usize>>,
    lands: bool,
}

impl Section for Draft {
    fn save(&mut self) -> bool {
        self.lands
    }
    fn reset(&mut self) {
        *self.resets.borrow_mut() += 1;
    }
}

const DIRTY: Flags = Flags {
    dirty: true,
    busy: false,
    can_save: true,
};

pub(crate) fn attach(ws: &SettingsWorkspace, lands: bool) -> Rc<RefCell<usize>> {
    let resets = Rc::new(RefCell::new(0));
    ws.borrow_mut().attach(Box::new(Draft {
        resets: resets.clone(),
        lands,
    }));
    ws.borrow_mut().publish(DIRTY);
    resets
}

/// The user settings host over `state`, alone in a window, with the routes it asks for.
pub(crate) fn lone_user_host(
    cx: &mut TestAppContext,
    section: UserSection,
    state: AppState,
    opened_over: Option<CommunityId>,
) -> (
    Entity<UserSettingsHost>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<Route>>>,
) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let ctx = SlotCx {
        state: Arc::new(state),
        ..SlotCx::default()
    };
    let (host, vcx) = cx.add_window_view(|_, cx| {
        let mut h = UserSettingsHost::new(Some(section), None, ctx, cx);
        h.set_opened_over(opened_over);
        h
    });
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
    let routes = Rc::new(RefCell::new(Vec::new()));
    let log = routes.clone();
    vcx.update(|_, cx| {
        cx.subscribe(&host, move |_, e: &SettingsEvent, _| {
            let SettingsEvent::Navigate(route) = e;
            log.borrow_mut().push(route.clone());
        })
        .detach();
    });
    vcx.run_until_parked();
    (host, vcx, routes)
}

/// One server's settings over `state`, alone in a window, with what they ask of the app.
pub(crate) fn lone_server_view(
    cx: &mut TestAppContext,
    community: CommunityId,
    section: Option<ServerSection>,
    state: AppState,
) -> (
    Entity<ServerSettingsView>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<ServerEvent>>>,
) {
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, vcx) = cx.add_window_view(|window, cx| {
        ServerSettingsView::new(
            community,
            Arc::new(state),
            None,
            Clock::Fixed {
                now: 1_800_000_000,
                utc: true,
            },
            section,
            window,
            cx,
        )
    });
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(800.0)));
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = events.clone();
    vcx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &ServerEvent, _| {
            log.borrow_mut().push(e.clone());
        })
        .detach();
    });
    vcx.run_until_parked();
    (view, vcx, events)
}

/// A server owned by someone else, where the viewer holds `access`.
pub(crate) fn server_with(access: CommunityAccess) -> AppState {
    let mut s = AppState::default();
    s.account.user_id = Some(UserId([9; 16]));
    s.account.username = "viewer".into();
    s.communities.push(Community {
        id: COMMUNITY,
        name: "Midgard".into(),
        owner: UserId([2; 16]),
        policy_version: 1,
    });
    s.roles.access.insert(COMMUNITY, access);
    s
}

fn announced(vcx: &mut VisualTestContext) -> (Option<u64>, Option<String>) {
    vcx.update(|window, cx| {
        (
            dilla_desktop_ui::a11y::announcement_seq(window, cx),
            dilla_desktop_ui::a11y::last_announcement(window, cx).map(|s| s.to_string()),
        )
    })
}

pub(crate) fn redraw(vcx: &mut VisualTestContext) {
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
}

// ---- opening ----

/// Design §1: the gear and Ctrl+, open You (on Profile, the switch on "You").
#[gpui::test]
fn gear_and_ctrl_comma_open_you(cx: &mut TestAppContext) {
    let (app, vcx) = shell_app(cx);
    assert_eq!(screen(&app, vcx), "shell");
    ctrl_comma(vcx);
    assert_eq!(screen(&app, vcx), "settings");
    let host = user_host(&app, vcx);
    assert_eq!(
        host.read_with(vcx, |h, _| h.section()),
        UserSection::Profile
    );
    assert_eq!(tabs(vcx)[0], ("You".to_owned(), true));

    press(vcx, "escape");
    assert_eq!(screen(&app, vcx), "shell");
    click_node(vcx, "Button", t("shell.rail.settings"));
    assert_eq!(screen(&app, vcx), "settings", "the gear opens You too");
    let host = user_host(&app, vcx);
    assert_eq!(
        host.read_with(vcx, |h, _| h.section()),
        UserSection::Profile
    );
    assert_eq!(tabs(vcx)[0], ("You".to_owned(), true));
}

/// Design §1: the server menu opens that server's settings, on the first section the person may use (the owner's
/// Overview), the switch on the server.
#[gpui::test]
fn server_menu_opens_that_server_on_its_first_allowed_section(cx: &mut TestAppContext) {
    let (app, vcx) = shell_app(cx);
    click_selector(vcx, "server-settings-open");
    click_selector(vcx, "menu-item-settings");
    assert_eq!(screen(&app, vcx), "server-settings");
    let view = server_view(&app, vcx);
    let state_name = view.read_with(vcx, |v, _| v.community());
    assert_ne!(state_name, CommunityId([0; 16]));
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Overview)
    );
    assert_eq!(
        tabs(vcx),
        vec![("You".to_owned(), false), ("Server".to_owned(), true)]
    );
    assert_eq!(
        nav_links(vcx).first().map(String::as_str),
        Some("Overview"),
        "the server's nav alone, its first section first"
    );
    assert!(
        !nav_links(vcx).iter().any(|l| l == "Profile"),
        "no You section in the server's nav"
    );
}

/// The switch reads "You | Server" (Jonas, 2026-12-18: the plain word, not the server's name, which was cut short) and
/// moves between the two hosts, each on its first section.
#[gpui::test]
fn switch_moves_between_you_and_server(cx: &mut TestAppContext) {
    let (app, vcx) = shell_app(cx);
    ctrl_comma(vcx);
    assert_eq!(
        tabs(vcx),
        vec![("You".to_owned(), true), ("Server".to_owned(), false)]
    );
    assert!(nav_links(vcx).contains(&"Devices & sync".to_owned()));
    assert!(
        !nav_links(vcx).iter().any(|l| l == "Overview"),
        "no server section in the You nav"
    );
    click_tab(vcx, "Server");
    assert_eq!(screen(&app, vcx), "server-settings");
    let view = server_view(&app, vcx);
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Overview)
    );
    assert_eq!(
        tabs(vcx),
        vec![("You".to_owned(), false), ("Server".to_owned(), true)]
    );
    click_tab(vcx, "You");
    assert_eq!(screen(&app, vcx), "settings");
    let host = user_host(&app, vcx);
    assert_eq!(
        host.read_with(vcx, |h, _| h.section()),
        UserSection::Profile
    );
}

/// Ruling R7: with no server open the switch draws "You" alone.
#[gpui::test]
fn no_server_open_shows_you_only(cx: &mut TestAppContext) {
    let (_host, vcx, _) = lone_user_host(
        cx,
        UserSection::Profile,
        support::managed_state(COMMUNITY),
        None,
    );
    assert_eq!(tabs(vcx), vec![("You".to_owned(), true)]);
    // Opened over a server, the server is offered.
    let (_host, vcx, _) = lone_user_host(
        cx,
        UserSection::Profile,
        support::managed_state(COMMUNITY),
        Some(COMMUNITY),
    );
    assert_eq!(
        tabs(vcx),
        vec![("You".to_owned(), true), ("Server".to_owned(), false)]
    );
}

// ---- the draft guard (review focus 1) ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    NavItem,
    CloseButton,
    Escape,
    Switch,
    Route,
    /// Task 6: Enter in the search field, on the first result.
    SearchResult,
}

const WAYS: [Way; 6] = [
    Way::NavItem,
    Way::CloseButton,
    Way::Escape,
    Way::Switch,
    Way::Route,
    Way::SearchResult,
];

/// Task 6: the query whose first result is the way's destination (Devices & sync, Channels).
fn search_query(host: Host) -> &'static str {
    match host {
        Host::You => "sync",
        Host::Server => "channels",
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Host {
    You,
    Server,
}

/// Opens the host on its draft section (Profile, Overview) with a typed draft; answers the field's label.
fn open_with_draft(app: &Entity<AppView>, vcx: &mut VisualTestContext, host: Host) -> &'static str {
    let label = match host {
        Host::You => {
            ctrl_comma(vcx);
            t("profile.display.label")
        }
        Host::Server => {
            click_selector(vcx, "server-settings-open");
            click_selector(vcx, "menu-item-settings");
            t("admin.overview.name")
        }
    };
    type_into(vcx, label, " draft");
    let _ = app;
    label
}

fn workspace(app: &Entity<AppView>, vcx: &mut VisualTestContext, host: Host) -> SettingsWorkspace {
    match host {
        Host::You => user_host(app, vcx).read_with(vcx, |h, _| h.workspace()),
        Host::Server => server_view(app, vcx).read_with(vcx, |v, _| v.workspace()),
    }
}

fn take_way(app: &Entity<AppView>, vcx: &mut VisualTestContext, host: Host, way: Way) {
    match way {
        Way::NavItem => click_selector(
            vcx,
            match host {
                Host::You => "nav-item-devices",
                Host::Server => "nav-item-server:channels",
            },
        ),
        Way::CloseButton => click_selector(vcx, "settings-close"),
        Way::Escape => press(vcx, "escape"),
        Way::Switch => click_tab(
            vcx,
            match host {
                Host::You => "Server",
                Host::Server => "You",
            },
        ),
        Way::Route => {
            let route = match host {
                Host::You => Route::Settings(Some(UserSection::Devices)),
                Host::Server => Route::ServerSettings {
                    community: server_view(app, vcx).read_with(vcx, |v, _| v.community()),
                    section: Some(ServerSection::Channels),
                },
            };
            app.update_in(vcx, |a, window, cx| a.open_route(&route, window, cx));
            vcx.run_until_parked();
        }
        Way::SearchResult => press(vcx, "enter"),
    }
}

/// Where the host is: the screen, and its section.
fn place(app: &Entity<AppView>, vcx: &mut VisualTestContext) -> (&'static str, Option<String>) {
    let name = screen(app, vcx);
    let section = match name {
        "settings" => Some(format!(
            "{:?}",
            user_host(app, vcx).read_with(vcx, |h, _| h.section())
        )),
        "server-settings" => Some(format!(
            "{:?}",
            server_view(app, vcx).read_with(vcx, |v, _| v.active())
        )),
        _ => None,
    };
    (name, section)
}

/// Review focus 1: in a Profile draft and in an Overview draft, every way out — a nav item, the close button, Escape,
/// the audience switch and a settings route from the app — opens "Discard unsaved changes?" with "Keep editing" and
/// "Discard changes". Keep editing leaves the draft, the section and the focus where they were (the field, unless a
/// pointer click focused the control it pressed first); Discard goes to the destination.
#[gpui::test]
fn every_way_out_of_a_dirty_draft_asks_first(cx: &mut TestAppContext) {
    for host in [Host::You, Host::Server] {
        for way in WAYS {
            let (app, vcx) = shell_app(cx);
            let field = open_with_draft(&app, vcx, host);
            let ws = workspace(&app, vcx, host);
            let at = place(&app, vcx);
            assert_eq!(
                focused(vcx).map(|f| f.1),
                Some(field.to_owned()),
                "{host:?}: the field has the focus"
            );
            if way == Way::SearchResult {
                // The person types in the search field: that is where they are when Enter opens the first result.
                type_into(
                    vcx,
                    t("settingsRedesign.search.placeholder"),
                    search_query(host),
                );
            }
            let before = focused(vcx);

            take_way(&app, vcx, host, way);
            let prompt = ws
                .borrow()
                .prompt()
                .unwrap_or_else(|| panic!("{host:?} {way:?}: the prompt opens"));
            assert_eq!(prompt.title, "Discard unsaved changes?");
            assert_eq!(prompt.cancel_label, "Keep editing");
            assert_eq!(prompt.confirm_label, "Discard changes");
            let tree = tree_now(vcx);
            assert!(tree.has("Button", "Keep editing"), "{host:?} {way:?}");
            assert!(tree.has("Button", "Discard changes"), "{host:?} {way:?}");
            assert_eq!(place(&app, vcx), at, "{host:?} {way:?}: nothing moved");

            click_node(vcx, "Button", "Keep editing");
            assert!(ws.borrow().prompt().is_none(), "{host:?} {way:?}");
            assert_eq!(place(&app, vcx), at, "{host:?} {way:?}: the section stays");
            assert!(
                ws.borrow().flags().is_some_and(|f| f.dirty),
                "{host:?} {way:?}: the draft stays"
            );
            // Every way, a click on a nav item, the close button or a tab included: the focus is back on the field.
            assert_eq!(
                focused(vcx),
                before,
                "{host:?} {way:?}: the field has the focus again"
            );

            // Again, and Discard: the destination.
            take_way(&app, vcx, host, way);
            assert!(
                ws.borrow().prompt().is_some(),
                "{host:?} {way:?}: asks again"
            );
            click_node(vcx, "Button", "Discard changes");
            let (screen_now, section_now) = place(&app, vcx);
            match (host, way) {
                (_, Way::CloseButton | Way::Escape) => assert_eq!(screen_now, "shell"),
                (Host::You, Way::Switch) => assert_eq!(screen_now, "server-settings"),
                (Host::Server, Way::Switch) => assert_eq!(screen_now, "settings"),
                (Host::You, _) => assert_eq!(section_now.as_deref(), Some("Devices")),
                (Host::Server, _) => assert_eq!(section_now.as_deref(), Some("Some(Channels)")),
            }
        }
    }
}

/// Review focus 1 (Task 6): a link inside a section (Music's "Open Bot", which opens Bot) is a way out like the nav's:
/// with something unsaved it asks first, Keep editing hands the focus back to where the person was, Discard goes. The
/// link shows over a Bot that is not ready yet, where Music's own rows are held (Task 20 review), so what is unsaved is
/// an operation still on its way (the web's `useSettingsPendingOperation`).
#[gpui::test]
fn an_in_body_link_out_of_a_dirty_draft_asks_first(cx: &mut TestAppContext) {
    let mut state = server_with(CommunityAccess {
        loaded: true,
        manage_community: true,
        ..CommunityAccess::default()
    });
    state.bot_admin.installation.insert(
        COMMUNITY,
        dilla_client::state::bot_admin::Installation {
            id: [4; 16],
            state: 2,
            revision: 1,
            user_id: None,
            capabilities: 1,
            updated_at: 0,
            restart_requested: 0,
            restart_handled: 0,
            version: None,
            music_volume: 50,
            music_idle_minutes: 15,
        },
    );
    let (view, vcx, _) = lone_server_view(cx, COMMUNITY, Some(ServerSection::Music), state);
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(1600.0)));
    redraw(vcx);
    let ws = view.read_with(vcx, |v, _| v.workspace());
    ws.borrow_mut().set_pending_operations(1);
    redraw(vcx);
    // The person was in the search field.
    let (x, y) = field_centre(vcx, t("settingsRedesign.search.placeholder"));
    vcx.simulate_click(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    let before = focused(vcx);
    assert_eq!(
        before.as_ref().map(|f| f.1.as_str()),
        Some(t("settingsRedesign.search.placeholder"))
    );
    click_selector(vcx, "music-open-bot");
    assert!(ws.borrow().prompt().is_some(), "the link asks first");
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Music)
    );
    click_node(vcx, "Button", "Keep editing");
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Music)
    );
    assert_eq!(focused(vcx), before, "the focus is back where it was");
    click_selector(vcx, "music-open-bot");
    click_node(vcx, "Button", "Discard changes");
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Bot)
    );
}

/// Review focus 4 (Task 6): settings opened with no section (the server menu) stay on the section they showed when a
/// later grant would order an earlier one first: the view does not move, and its draft stays.
#[gpui::test]
fn a_grant_never_moves_settings_opened_without_a_section(cx: &mut TestAppContext) {
    let manage_roles = CommunityAccess {
        loaded: true,
        manage_roles: true,
        ..CommunityAccess::default()
    };
    let (view, vcx, _) = lone_server_view(cx, COMMUNITY, None, server_with(manage_roles.clone()));
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Members),
        "Members is the first section this access allows (Roles is in its nav too)"
    );
    assert_eq!(
        view.read_with(vcx, |v, _| v.requested()),
        Some(ServerSection::Members),
        "the shown section is pinned as the one asked for"
    );
    let ws = view.read_with(vcx, |v, _| v.workspace());
    attach(&ws, true);
    // Manage server is granted: Overview would now come first.
    let granted = server_with(CommunityAccess {
        manage_community: true,
        ..manage_roles
    });
    view.update(vcx, |v, cx| v.set_state(Arc::new(granted), cx));
    redraw(vcx);
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Members),
        "the view stays on the shown section"
    );
    assert!(
        ws.borrow().flags().is_some_and(|f| f.dirty),
        "with its draft"
    );
    assert!(ws.borrow().prompt().is_none());
}

// ---- the draft bar ----

/// README §4: the draft bar says "Unsaved changes" with Reset and Save, "Saving…" while the save runs, "Saved" for about
/// 1.8 s once it lands (said once), then goes.
#[gpui::test]
fn draft_bar_shows_unsaved_then_saving_then_saved_then_hides(cx: &mut TestAppContext) {
    let (host, vcx, _) = lone_user_host(cx, UserSection::Keyboard, AppState::default(), None);
    let ws = host.read_with(vcx, |h, _| h.workspace());
    assert!(vcx.debug_bounds("draft-bar").is_none(), "no draft, no bar");
    attach(&ws, true);
    redraw(vcx);
    let tree = tree_now(vcx);
    assert!(tree.has("Status", "Unsaved changes"));
    assert!(tree.has("Button", "Reset") && tree.has("Button", "Save"));
    assert!(vcx.debug_bounds("draft-bar").is_some());

    // Save: the section takes it and runs it (busy).
    click_node(vcx, "Button", "Save");
    ws.borrow_mut().publish(Flags {
        busy: true,
        ..DIRTY
    });
    redraw(vcx);
    assert!(tree_now(vcx).has("Status", "Saving…"));

    // It lands: clean again.
    let (before, _) = announced(vcx);
    ws.borrow_mut().publish(Flags::default());
    redraw(vcx);
    let tree = tree_now(vcx);
    assert!(!tree.has("Button", "Save"), "Saved has no buttons");
    // Said once, by one channel (review finding 3): the bar's status is a polite live region that now names "Saved";
    // nothing else announces it.
    // (`tree_now` leaves `live` out: read it from the frame's own update.)
    let saved: Vec<_> = vcx.update(|window, _| {
        let update = window.a11y_tree_update().expect("accessibility is on");
        update
            .nodes
            .iter()
            .filter(|(_, n)| {
                n.role() == gpui::accesskit::Role::Status && n.label() == Some("Saved")
            })
            .map(|(_, n)| n.live())
            .collect()
    });
    assert_eq!(
        saved,
        [Some(gpui::accesskit::Live::Polite)],
        "one Saved status, a polite live region"
    );
    assert_eq!(announced(vcx).0, before, "no second announcement");
    redraw(vcx);
    assert_eq!(
        announced(vcx).0,
        before,
        "a later frame says nothing either"
    );

    vcx.executor()
        .advance_clock(dilla_desktop_ui::components::settings::states::SAVED_SHOWN);
    vcx.run_until_parked();
    redraw(vcx);
    assert!(vcx.debug_bounds("draft-bar").is_none(), "Saved went");
}

/// README §4: a failed save keeps the bar, edged `danger-border`, saying "Changes could not be saved. Try again.", with
/// Reset and Save.
#[gpui::test]
fn failed_save_keeps_bar_with_danger_border_and_text(cx: &mut TestAppContext) {
    let (host, vcx, _) = lone_user_host(cx, UserSection::Keyboard, AppState::default(), None);
    let ws = host.read_with(vcx, |h, _| h.workspace());
    attach(&ws, false);
    redraw(vcx);
    click_node(vcx, "Button", "Save");
    redraw(vcx);
    let tree = tree_now(vcx);
    assert!(tree.has("Status", "Changes could not be saved. Try again."));
    assert!(tree.has("Button", "Reset") && tree.has("Button", "Save"));
    let state = settings_host::draft_state(&ws.borrow(), false);
    assert_eq!(state, Some(DraftState::Failed));
    assert_eq!(
        draft_border(DraftState::Failed),
        dilla_desktop_ui::tokens::color::DANGER_BORDER
    );
}

/// Ruling R2: the server settings hand their one guard to the slot sections too.
#[gpui::test]
fn slot_sections_get_the_workspace_in_the_server_host(cx: &mut TestAppContext) {
    for section in [
        ServerSection::Roles,
        ServerSection::Bot,
        ServerSection::Music,
    ] {
        let (view, vcx, _) = lone_server_view(
            cx,
            COMMUNITY,
            Some(section),
            support::managed_state(COMMUNITY),
        );
        assert_eq!(view.read_with(vcx, |v, _| v.active()), Some(section));
        let (handed, own) = view.read_with(vcx, |v, _| (v.handed_workspace(), v.workspace()));
        let handed = handed.unwrap_or_else(|| panic!("{section:?}: SlotCx.workspace is Some"));
        assert!(
            Rc::ptr_eq(&handed, &own),
            "{section:?}: the view's own guard"
        );
        vcx.update(|window, _| window.remove_window());
    }
}

// ---- access ----

/// Review focus 3: a member's nav is Members, Self-service roles and Leave server, and nothing else is drawn or reached
/// by Tab and the arrows.
#[gpui::test]
fn member_sees_people_and_leave_only(cx: &mut TestAppContext) {
    let member = CommunityAccess {
        loaded: true,
        ..CommunityAccess::default()
    };
    let (_view, vcx, _) = lone_server_view(cx, COMMUNITY, None, server_with(member));
    let expected = ["Members", "Self-service roles", "Leave server"];
    assert_eq!(nav_links(vcx), expected);
    // The People group's heading alone: the groups with nothing to show are not drawn (the danger item has a rule).
    assert!(vcx.debug_bounds("nav-heading-People").is_some());
    for gone in [
        "nav-heading-Server",
        "nav-heading-Bot",
        "nav-heading-Moderation",
    ] {
        assert!(vcx.debug_bounds(gone).is_none(), "no {gone}");
    }
    assert!(
        vcx.debug_bounds("nav-rule-server:danger").is_some(),
        "the rule before Leave server"
    );
    // Tab reaches the nav once; the arrows walk exactly its three items.
    let mut reached = Vec::new();
    for _ in 0..12 {
        press(vcx, "tab");
        if let Some((role, name)) = focused(vcx)
            && role == "Link"
        {
            reached.push(name);
            break;
        }
    }
    assert!(!reached.is_empty(), "Tab reaches the nav");
    for key in ["down", "down", "down", "down", "up", "home", "end"] {
        press(vcx, key);
        let (role, name) = focused(vcx).expect("the focus stays in the nav");
        assert_eq!(role, "Link");
        reached.push(name);
    }
    reached.sort();
    reached.dedup();
    let mut want: Vec<String> = expected.iter().map(|s| (*s).to_owned()).collect();
    want.sort();
    assert_eq!(reached, want);
    // Tab leaves the nav: no second stop among its items.
    press(vcx, "tab");
    assert!(
        focused(vcx).is_none_or(|(role, _)| role != "Link"),
        "one tab stop for the list"
    );
}

/// Review focus 4 (ruling R5): on Roles with a dirty draft, Manage roles is revoked. The frame shows the first allowed
/// section with the access-changed banner once at its top; the sentence is said once (politely); the draft is gone
/// without a prompt; a later frame says nothing again; navigating clears the banner; access given back draws none.
#[gpui::test]
fn losing_access_moves_on_with_one_banner(cx: &mut TestAppContext) {
    let moderator = CommunityAccess {
        loaded: true,
        manage_roles: true,
        manage_community: true,
        ..CommunityAccess::default()
    };
    let demoted = CommunityAccess {
        manage_roles: false,
        ..moderator.clone()
    };
    let (view, vcx, events) = lone_server_view(
        cx,
        COMMUNITY,
        Some(ServerSection::Roles),
        server_with(moderator.clone()),
    );
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Roles)
    );
    let ws = view.read_with(vcx, |v, _| v.workspace());
    let resets = attach(&ws, true);
    redraw(vcx);
    assert!(ws.borrow().footer().is_some(), "a dirty draft on Roles");
    let sentence = t("settingsRedesign.access.changed");
    let (before, _) = announced(vcx);

    view.update(vcx, |v, cx| {
        v.set_state(Arc::new(server_with(demoted.clone())), cx)
    });
    vcx.run_until_parked();
    redraw(vcx);
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Overview),
        "the first section still allowed"
    );
    let tree = tree_now(vcx);
    let banners = tree
        .nodes
        .iter()
        .filter(|n| n.role == "Status" && n.name() == Some(sentence))
        .count();
    assert_eq!(banners, 1, "one banner");
    let banner = vcx
        .debug_bounds("settings-banner-access-changed")
        .expect("the banner is drawn");
    let column = vcx
        .debug_bounds("settings-column")
        .expect("the section column");
    assert!(
        banner.top() <= column.top() + gpui::px(17.0),
        "at the top of the section: {banner:?} in {column:?}"
    );
    let (seq, text) = announced(vcx);
    assert_eq!(text.as_deref(), Some(sentence));
    assert_eq!(seq, before.map(|s| s + 1).or(Some(1)), "said exactly once");
    assert!(ws.borrow().footer().is_none(), "the draft is gone");
    assert!(ws.borrow().prompt().is_none(), "no prompt");
    assert_eq!(*resets.borrow(), 1, "the draft was reset, not saved");
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| matches!(e, ServerEvent::Announce(_))),
        "no toast"
    );

    redraw(vcx);
    assert_eq!(announced(vcx).0, seq, "a later frame says nothing again");
    view.update(vcx, |v, cx| {
        v.set_state(Arc::new(server_with(demoted.clone())), cx)
    });
    redraw(vcx);
    assert_eq!(announced(vcx).0, seq, "the same access says nothing again");

    view.update(vcx, |v, cx| {
        v.request(Dest::Section(SectionId::Server(ServerSection::Danger)), cx)
    });
    redraw(vcx);
    assert!(!view.read_with(vcx, |v, _| v.access_banner()));
    assert!(vcx.debug_bounds("settings-banner-access-changed").is_none());

    view.update(vcx, |v, cx| {
        v.set_state(Arc::new(server_with(moderator.clone())), cx)
    });
    redraw(vcx);
    assert!(vcx.debug_bounds("settings-banner-access-changed").is_none());
    assert_eq!(announced(vcx).0, seq, "access given back says nothing");
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Danger)
    );
}

/// Review finding 2: settings opened from the server menu or the switch request no section; the one on show (Overview)
/// is lost when Manage server is revoked. That is said as a requested loss is: the banner once, the sentence once, the
/// draft gone without a prompt.
#[gpui::test]
fn losing_an_unrequested_section_is_said_too(cx: &mut TestAppContext) {
    let moderator = CommunityAccess {
        loaded: true,
        manage_roles: true,
        manage_community: true,
        ..CommunityAccess::default()
    };
    let demoted = CommunityAccess {
        manage_community: false,
        ..moderator.clone()
    };
    let (view, vcx, _) = lone_server_view(cx, COMMUNITY, None, server_with(moderator));
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Overview)
    );
    let ws = view.read_with(vcx, |v, _| v.workspace());
    // Overview's own draft: its name, typed.
    type_into(vcx, t("admin.overview.name"), " draft");
    redraw(vcx);
    assert!(
        ws.borrow().flags().is_some_and(|f| f.dirty),
        "a dirty draft on Overview"
    );
    let sentence = t("settingsRedesign.access.changed");
    let (before, _) = announced(vcx);

    view.update(vcx, |v, cx| {
        v.set_state(Arc::new(server_with(demoted.clone())), cx)
    });
    vcx.run_until_parked();
    redraw(vcx);
    let active = view.read_with(vcx, |v, _| v.active());
    assert!(
        active.is_some_and(|s| s != ServerSection::Overview),
        "moved on: {active:?}"
    );
    let banners = tree_now(vcx)
        .nodes
        .iter()
        .filter(|n| n.role == "Status" && n.name() == Some(sentence))
        .count();
    assert_eq!(banners, 1, "one banner");
    let (seq, text) = announced(vcx);
    assert_eq!(text.as_deref(), Some(sentence));
    assert_eq!(seq, before.map(|s| s + 1).or(Some(1)), "said exactly once");
    assert!(ws.borrow().footer().is_none(), "the draft is gone");
    assert!(ws.borrow().prompt().is_none(), "no prompt");
    assert!(
        ws.borrow().flags().is_none_or(|f| !f.dirty),
        "nothing dirty is held"
    );

    view.update(vcx, |v, cx| {
        v.set_state(Arc::new(server_with(demoted.clone())), cx)
    });
    redraw(vcx);
    assert_eq!(announced(vcx).0, seq, "the same access says nothing again");
}

// ---- routes ----

/// Review finding 4: a route to a server's section names its server. Over the person's own settings (opened over
/// Midgard Crew) and over Midgard Crew's settings, a route to another server's Channels opens that server's settings
/// on Channels: not Midgard Crew's, and not that server's first section.
#[gpui::test]
fn a_route_to_another_servers_section_keeps_its_server_and_section(cx: &mut TestAppContext) {
    const OTHER: CommunityId = CommunityId([0x42; 16]);
    let route = Route::ServerSettings {
        community: OTHER,
        section: Some(ServerSection::Channels),
    };
    for over in [Host::You, Host::Server] {
        let (app, vcx) = shell_app(cx);
        match over {
            Host::You => ctrl_comma(vcx),
            Host::Server => {
                click_selector(vcx, "server-settings-open");
                click_selector(vcx, "menu-item-settings");
                assert_ne!(
                    server_view(&app, vcx).read_with(vcx, |v, _| v.community()),
                    OTHER
                );
            }
        }
        app.update_in(vcx, |a, window, cx| a.open_route(&route, window, cx));
        vcx.run_until_parked();
        assert_eq!(screen(&app, vcx), "server-settings", "{over:?}");
        let view = server_view(&app, vcx);
        assert_eq!(
            view.read_with(vcx, |v, _| (v.community(), v.requested())),
            (OTHER, Some(ServerSection::Channels)),
            "{over:?}: that server, on that section"
        );
    }
}

// ---- call bar and identity ----

/// A state where this device is in a call in `general`.
fn in_a_call() -> (AppState, ChannelId) {
    let mut s = support::managed_state(COMMUNITY);
    let general = s.channels[0].id;
    s.voice.call = dilla_client::state::voice::OwnCall {
        phase: dilla_client::calls::CallPhase::In,
        channel: Some(general),
        community: Some(COMMUNITY),
        ..Default::default()
    };
    (s, general)
}

/// Design §9 "In a call": the bar above the section in both hosts; Return to call goes to the call (through the guard).
#[gpui::test]
fn return_to_call_bar_routes_to_the_call(cx: &mut TestAppContext) {
    let (state, general) = in_a_call();
    let call = Route::Channel {
        community: COMMUNITY,
        channel: Some(general),
    };
    let (_host, vcx, routes) = lone_user_host(cx, UserSection::Voice, state.clone(), None);
    assert!(vcx.debug_bounds("settings-call-bar").is_some());
    // states.html `.callbar i`: a 7 x 7 `--ok` dot, 10 before the line.
    let dot = vcx
        .debug_bounds("settings-call-dot")
        .expect("the bar's dot");
    let text = vcx
        .debug_bounds("settings-call-text")
        .expect("the bar's line");
    assert!(
        (f32::from(dot.size.width) - 7.0).abs() < 0.5
            && (f32::from(dot.size.height) - 7.0).abs() < 0.5,
        "7 x 7: {dot:?}"
    );
    let gap = f32::from(text.origin.x) - f32::from(dot.origin.x + dot.size.width);
    assert!((gap - 10.0).abs() < 0.5, "10 before the line: {gap}");
    click_selector(vcx, "settings-return-call");
    assert_eq!(routes.borrow().last(), Some(&call));

    let (_view, vcx, events) =
        lone_server_view(cx, COMMUNITY, Some(ServerSection::Overview), state);
    assert!(vcx.debug_bounds("settings-call-bar").is_some());
    click_selector(vcx, "settings-return-call");
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| *e == ServerEvent::Navigate(call.clone())),
        "the server settings go to the call: {:?}",
        events.borrow()
    );

    // Out of a call there is no bar.
    let (_host, vcx, _) = lone_user_host(
        cx,
        UserSection::Voice,
        support::managed_state(COMMUNITY),
        None,
    );
    assert!(vcx.debug_bounds("settings-call-bar").is_none());
}

/// Design §2: "Server settings · {Owner | Moderator | Member}": owner is the owner; a moderator holds Manage server,
/// Manage roles, Ban, Kick or View audit log; anyone else is a member.
#[gpui::test]
fn identity_role_line_is_owner_moderator_or_member(cx: &mut TestAppContext) {
    let mut owner = server_with(CommunityAccess {
        loaded: true,
        ..CommunityAccess::default()
    });
    owner.communities[0].owner = UserId([9; 16]);
    assert_eq!(
        settings_host::role_line(&owner, COMMUNITY),
        "Server settings · Owner"
    );
    for one in [
        CommunityAccess {
            manage_community: true,
            ..CommunityAccess::default()
        },
        CommunityAccess {
            manage_roles: true,
            ..CommunityAccess::default()
        },
        CommunityAccess {
            ban_members: true,
            ..CommunityAccess::default()
        },
        CommunityAccess {
            kick_members: true,
            ..CommunityAccess::default()
        },
        CommunityAccess {
            view_audit_log: true,
            ..CommunityAccess::default()
        },
    ] {
        let s = server_with(CommunityAccess {
            loaded: true,
            ..one
        });
        assert_eq!(
            settings_host::role_line(&s, COMMUNITY),
            "Server settings · Moderator"
        );
    }
    let member = server_with(CommunityAccess {
        loaded: true,
        create_invite: true,
        manage_channels: true,
        ..CommunityAccess::default()
    });
    assert_eq!(
        settings_host::role_line(&member, COMMUNITY),
        "Server settings · Member"
    );
    // The server host draws the server's identity block; the You host the person's, and the version line.
    let (_view, vcx, _) = lone_server_view(cx, COMMUNITY, None, member);
    assert!(vcx.debug_bounds("settings-identity-server").is_some());
    assert!(vcx.debug_bounds("settings-version").is_none(), "You only");
    let (_host, vcx, _) = lone_user_host(cx, UserSection::Profile, AppState::default(), None);
    assert!(vcx.debug_bounds("settings-identity-person").is_some());
    assert!(vcx.debug_bounds("settings-version").is_some());
    assert_eq!(
        settings_host::version_line(),
        format!("Dilla {}", env!("CARGO_PKG_VERSION"))
    );
}

// ---- row status ----

/// A row drawn with its status from the store.
struct RowView {
    key: settings_status::RowKey,
}

impl gpui::Render for RowView {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::ParentElement as _;
        let w = window.window_handle().window_id();
        gpui::div().child(
            dilla_desktop_ui::components::settings::row::SettingsRow::new(
                "call-sounds",
                "Call sounds",
            )
            .hint("A sound when someone joins or leaves your call")
            .status(settings_status::status(w, self.key.clone(), cx)),
        )
    }
}

/// README §4: an immediate change says "Saved" in its row; one that fails is back where it was, says so in the hint
/// ("Couldn’t save that. It is back to off.") and offers Try again, which sends it again.
#[gpui::test]
fn row_status_saved_then_failed_with_retry(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
    let key: settings_status::RowKey = (SectionId::User(UserSection::Voice), "call-sounds".into());
    let (_row, vcx) = cx.add_window_view({
        let key = key.clone();
        move |_, _| RowView { key }
    });
    vcx.run_until_parked();
    let status = |vcx: &mut VisualTestContext| {
        let key = key.clone();
        vcx.update(move |window, cx| {
            settings_status::status(window.window_handle().window_id(), key, cx)
        })
    };
    assert!(matches!(status(vcx), RowStatus::Idle));

    let sends = Rc::new(RefCell::new(0));
    let retry: settings_status::Retry = {
        let sends = sends.clone();
        Rc::new(move |_, _| *sends.borrow_mut() += 1)
    };
    let (tx, rx) = tokio::sync::oneshot::channel::<Result<(), ()>>();
    {
        let (key, retry) = (key.clone(), retry.clone());
        vcx.update(move |window, cx| {
            settings_status::track(rx, key, "off".into(), retry, window, cx)
        });
    }
    tx.send(Ok(())).expect("sent");
    vcx.run_until_parked();
    match status(vcx) {
        RowStatus::Saved { label, .. } => assert_eq!(label.as_ref(), "Saved"),
        _ => panic!("the row says Saved"),
    }

    let (tx, rx) = tokio::sync::oneshot::channel::<Result<(), ()>>();
    {
        let (key, retry) = (key.clone(), retry.clone());
        vcx.update(move |window, cx| {
            settings_status::track(rx, key, "off".into(), retry, window, cx)
        });
    }
    tx.send(Err(())).expect("sent");
    vcx.run_until_parked();
    match status(vcx) {
        RowStatus::Failed {
            message,
            retry_label,
            ..
        } => {
            assert_eq!(message.as_ref(), "Couldn’t save that. It is back to off.");
            assert_eq!(retry_label.as_ref(), "Try again");
        }
        _ => panic!("the row says it failed"),
    }
    // The row draws the failure with its Try again (the message is the row's description, which the tree snapshot does
    // not carry; its text is checked above).
    redraw(vcx);
    click_node(vcx, "Button", "Try again");
    assert_eq!(*sends.borrow(), 1, "Try again sends it again");

    // A sender that went away is a failure too.
    let (tx, rx) = tokio::sync::oneshot::channel::<Result<(), ()>>();
    drop(tx);
    let other: settings_status::RowKey = (SectionId::User(UserSection::Voice), "ptt".into());
    {
        let other = other.clone();
        vcx.update(move |window, cx| {
            settings_status::track(rx, other, "on".into(), retry, window, cx)
        });
    }
    vcx.run_until_parked();
    let other_status = vcx.update(move |window, cx| {
        settings_status::status(window.window_handle().window_id(), other, cx)
    });
    assert!(matches!(other_status, RowStatus::Failed { .. }));
}
