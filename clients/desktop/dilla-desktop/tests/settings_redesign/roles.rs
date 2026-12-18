//! Task 18: Roles as accordions (README §8b, METRICS.md §6). The list highest first and @everyone last; the editor's
//! header with Move up, Move down and Delete role; Name and display, then the "Permissions" bar (Expand all / Collapse
//! all) and four permission accordions whose headers are buttons named by title and live summary. The open groups are
//! kept while the settings stay open; the name is a draft the settings guard holds; a search result opens its group.

use std::cell::RefCell;
use std::rc::Rc;

use dilla_client::state::AppState;
use dilla_client::state::roles::{CommunityAccess, RoleSummary};
use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::members::roles::{self, RolesView};
use dilla_desktop::screens::settings_host::Dest;
use dilla_desktop::slots::SectionId;
use dilla_desktop::strings::{t, tf};
use dilla_desktop_ui::components::settings::accordion;
use gpui::{TestAppContext, VisualTestContext};

use crate::frame_app::{focused, lone_server_view, press, redraw, server_with, type_into};
use crate::support::{COMMUNITY, click_node, says, tree_now};

// ---- helpers ----

const CREW: [u8; 16] = [21; 16];
const DECK: [u8; 16] = [22; 16];

fn role(id: [u8; 16], name: &str, color: u32, position: u32, members: u32) -> RoleSummary {
    RoleSummary {
        id,
        name: name.into(),
        color,
        position,
        hoist: false,
        mentionable: false,
        allow: 0,
        deny: 0,
        members,
    }
}

/// Midgard, owned by the viewer: @everyone, Crew (the top role) and Deck below it.
fn midgard() -> AppState {
    let mut s = server_with(CommunityAccess {
        loaded: true,
        owner: true,
        administrator: true,
        manage_community: true,
        manage_roles: true,
        top: u32::MAX,
        everyone_id: Some([0; 16]),
        ..CommunityAccess::default()
    });
    s.communities[0].owner = s.account.user_id.expect("a viewer");
    s.roles.roles.insert(
        COMMUNITY,
        vec![
            role([0; 16], "@everyone", 0, 0, 0),
            role(DECK, "Deck", 0x7C_FF8E, 1, 1),
            role(CREW, "Crew", 0x5A_A8E6, 2, 2),
        ],
    );
    s
}

type View = gpui::Entity<dilla_desktop::screens::server_settings::ServerSettingsView>;

fn open(cx: &mut TestAppContext) -> (View, &mut VisualTestContext) {
    let (view, vcx, _) = lone_server_view(cx, COMMUNITY, Some(ServerSection::Roles), midgard());
    // Tall enough that every accordion is on screen for a click.
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(2400.0)));
    redraw(vcx);
    (view, vcx)
}

fn go(view: &View, vcx: &mut VisualTestContext, section: ServerSection) {
    view.update(vcx, |v, cx| {
        v.request(Dest::Section(SectionId::Server(section)), cx)
    });
    redraw(vcx);
    redraw(vcx);
}

fn window_of(vcx: &mut VisualTestContext) -> gpui::WindowId {
    vcx.update(|window, _| window.window_handle().window_id())
}

fn header(group: &str, summary: &str) -> String {
    format!(
        "{}, {summary}",
        t(&format!("settingsRedesign.roles.group.{group}"))
    )
}

fn of(on: usize, total: usize) -> String {
    roles::summary(on, total)
}

/// Whether the accordion header named `name` is expanded (`None`: not drawn).
fn expanded(vcx: &mut VisualTestContext, name: &str) -> Option<bool> {
    tree_now(vcx)
        .nodes
        .iter()
        .find(|n| n.role == "Button" && n.name() == Some(name))
        .and_then(|n| n.expanded)
}

/// The names Tab reaches, in order (stops when the walk comes round).
fn tab_walk(vcx: &mut VisualTestContext) -> Vec<String> {
    let mut walk: Vec<String> = Vec::new();
    for _ in 0..80 {
        press(vcx, "tab");
        if let Some((_, n)) = focused(vcx) {
            if walk.contains(&n) {
                break;
            }
            walk.push(n);
        }
    }
    walk
}

fn tab_to(vcx: &mut VisualTestContext, name: &str) {
    for _ in 0..80 {
        press(vcx, "tab");
        if focused(vcx).is_some_and(|(_, n)| n == name) {
            return;
        }
    }
    panic!("Tab never reaches {name:?}");
}

// ---- accordions ----

/// Review focus 5: the header is a button named by title and summary, `aria-expanded`; Enter opens and Space closes; a
/// closed group's rows are not in the tab order; the header is at least 48 high; the chevron turns in 150 ms (none
/// under reduced motion).
#[gpui::test]
fn accordion_header_names_title_and_summary_and_expands(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let moderation = header("moderation", &of(0, 11));
    assert_eq!(expanded(vcx, &moderation), Some(false));
    let kick = t("perm.kick");
    assert!(
        !tab_walk(vcx).iter().any(|n| n == kick),
        "closed rows are not tab stops"
    );
    tab_to(vcx, &moderation);
    press(vcx, "enter");
    assert_eq!(expanded(vcx, &moderation), Some(true));
    assert!(tree_now(vcx).has("Switch", kick), "its rows show");
    assert_eq!(focused(vcx).map(|(_, n)| n), Some(moderation.clone()));
    press(vcx, "space");
    assert_eq!(expanded(vcx, &moderation), Some(false));
    let tree = tree_now(vcx);
    let height = tree
        .find("Button", &moderation)
        .and_then(|n| n.bounds)
        .map(|b| b[3])
        .expect("the header");
    assert!(height >= 48.0, "{height}");
    assert_eq!(accordion::turn_time(false).as_millis(), 150);
    assert_eq!(accordion::turn_time(true).as_millis(), 0);
}

#[gpui::test]
fn default_open_is_display_and_general(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let tree = tree_now(vcx);
    let display = tree
        .nodes
        .iter()
        .find(|n| {
            n.role == "Button"
                && n.name()
                    .is_some_and(|s| s.starts_with(t("settingsRedesign.roles.group.display")))
        })
        .expect("Name and display");
    assert_eq!(display.expanded, Some(true));
    assert_eq!(expanded(vcx, &header("general", &of(0, 9))), Some(true));
    assert_eq!(
        expanded(vcx, &header("moderation", &of(0, 11))),
        Some(false)
    );
    assert_eq!(expanded(vcx, &header("voice", &of(0, 8))), Some(false));
    assert_eq!(expanded(vcx, &header("music", &of(0, 1))), Some(false));
}

#[gpui::test]
fn summary_counts_update_live(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    click_node(vcx, "Switch", t("perm.send"));
    redraw(vcx);
    assert_eq!(expanded(vcx, &header("general", &of(1, 9))), Some(true));
}

#[gpui::test]
fn expand_all_then_collapse_all_acts_on_four_permission_groups_only(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    // Name and display closed first: Expand all leaves it so.
    let tree = tree_now(vcx);
    let display = tree
        .nodes
        .iter()
        .find(|n| {
            n.role == "Button"
                && n.name()
                    .is_some_and(|s| s.starts_with(t("settingsRedesign.roles.group.display")))
        })
        .and_then(|n| n.name().map(str::to_owned))
        .expect("Name and display");
    click_node(vcx, "Button", &display);
    redraw(vcx);
    assert_eq!(expanded(vcx, &display), Some(false));
    click_node(vcx, "Button", t("settingsRedesign.roles.expandAll"));
    redraw(vcx);
    for (g, n) in [
        ("general", 9),
        ("moderation", 11),
        ("voice", 8),
        ("music", 1),
    ] {
        assert_eq!(expanded(vcx, &header(g, &of(0, n))), Some(true), "{g}");
    }
    assert_eq!(expanded(vcx, &display), Some(false), "not Name and display");
    click_node(vcx, "Button", t("settingsRedesign.roles.collapseAll"));
    redraw(vcx);
    for (g, n) in [
        ("general", 9),
        ("moderation", 11),
        ("voice", 8),
        ("music", 1),
    ] {
        assert_eq!(expanded(vcx, &header(g, &of(0, n))), Some(false), "{g}");
    }
    assert!(tree_now(vcx).has("Button", t("settingsRedesign.roles.expandAll")));
}

#[gpui::test]
fn open_state_survives_role_and_section_switch_and_resets_on_reopen(cx: &mut TestAppContext) {
    let (view, vcx) = open(cx);
    let moderation = header("moderation", &of(0, 11));
    click_node(vcx, "Button", &moderation);
    redraw(vcx);
    assert_eq!(expanded(vcx, &moderation), Some(true));
    click_node(vcx, "Button", "Deck, 1");
    redraw(vcx);
    assert_eq!(expanded(vcx, &moderation), Some(true), "another role");
    go(&view, vcx, ServerSection::Members);
    go(&view, vcx, ServerSection::Roles);
    assert_eq!(
        expanded(vcx, &moderation),
        Some(true),
        "another section and back"
    );
    // The settings opened anew: the default.
    let (_again, vcx) = open(cx);
    assert_eq!(expanded(vcx, &moderation), Some(false));
}

// ---- the list and the editor's header ----

#[gpui::test]
fn roles_highest_first_everyone_last(cx: &mut TestAppContext) {
    let view = RolesView::of(&midgard(), COMMUNITY, None, None);
    let names: Vec<&str> = view.ordered.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Crew", "Deck", "@everyone"]);
    let (_view, vcx) = open(cx);
    let tree = tree_now(vcx);
    let y = |name: &str| {
        tree.find("Button", name)
            .and_then(|n| n.bounds)
            .map(|b| b[1])
            .unwrap_or_else(|| panic!("{name}"))
    };
    let everyone = format!("{}, 0", t("roles.everyone"));
    assert!(y("Crew, 2") < y("Deck, 1") && y("Deck, 1") < y(&everyone));
    assert!(says(&tree, t("settingsRedesign.roles.listNote")));
}

/// Tab reaches "Move Deck up", Enter moves it with the focus kept on the button, and Delete opens the confirm.
#[gpui::test]
fn move_and_delete_reachable_by_keyboard(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let w = window_of(vcx);
    let calls = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| roles::record_calls_for_tests(w, calls.clone(), cx));
    click_node(vcx, "Button", "Deck, 1");
    redraw(vcx);
    let up = tf("settingsRedesign.roles.moveUpNamed", &[("name", "Deck")]);
    tab_to(vcx, &up);
    press(vcx, "enter");
    let deck: String = DECK.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(*calls.borrow(), vec![format!("up {deck}")]);
    assert_eq!(focused(vcx).map(|(_, n)| n), Some(up), "the focus stays");
    let delete = tf("settingsRedesign.roles.deleteNamed", &[("name", "Deck")]);
    tab_to(vcx, &delete);
    press(vcx, "enter");
    redraw(vcx);
    assert!(says(
        &tree_now(vcx),
        &tf("roles.deleteTitle", &[("name", "Deck")])
    ));
}

// ---- permissions ----

#[gpui::test]
fn no_effect_permissions_stay_switchable_with_tag(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    click_node(vcx, "Button", t("settingsRedesign.roles.expandAll"));
    redraw(vcx);
    let tree = tree_now(vcx);
    for key in ["manageMessages", "auditLog", "mute", "move", "nicknames"] {
        let switch = tree
            .find("Switch", t(&format!("perm.{key}")))
            .unwrap_or_else(|| panic!("{key}"));
        assert!(!switch.disabled, "{key} stays switchable");
    }
    // The tag and its hint are the row's (its description: "No effect yet. Kept for later. …").
    assert!(
        vcx.debug_bounds("settings-row-perm-manageMessages-tag-neutral")
            .is_some(),
        "tagged, not in the accent"
    );
    let description = vcx.update(|window, _| {
        window
            .a11y_tree_update()
            .expect("accessibility is on")
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(t("perm.manageMessages")) && n.description().is_some())
            .and_then(|(_, n)| n.description().map(str::to_owned))
    });
    assert_eq!(
        description.as_deref(),
        Some(
            format!(
                "{}. {}",
                t("settingsRedesign.roles.noEffect"),
                t("settingsRedesign.roles.noEffectHint")
            )
            .as_str()
        )
    );
}

#[gpui::test]
fn failed_permission_in_closed_group_marks_header(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let w = window_of(vcx);
    vcx.update(|_, cx| {
        dilla_desktop::screens::settings_status::mark_failed(
            w,
            (SectionId::Server(ServerSection::Roles), "perm-kick".into()),
            t("settingsRedesign.row.off").into(),
            Rc::new(|_, _| {}),
            cx,
        );
    });
    redraw(vcx);
    let failed = header("moderation", t("settingsRedesign.roles.summary.failed"));
    assert_eq!(expanded(vcx, &failed), Some(false));
    assert!(
        vcx.debug_bounds("accordion-roles-perm-moderation-summary-danger")
            .is_some(),
        "in danger"
    );
    click_node(vcx, "Button", &failed);
    redraw(vcx);
    assert_eq!(expanded(vcx, &header("moderation", &of(0, 11))), Some(true));
}

// ---- the name draft ----

/// Review focus 1: a typed name holds the switch to another role behind the unsaved-changes prompt; Discard opens it.
#[gpui::test]
fn role_name_draft_holds_the_switch_to_another_role(cx: &mut TestAppContext) {
    let (view, vcx) = open(cx);
    type_into(vcx, t("roles.editor.name"), " hands");
    redraw(vcx);
    let ws = view.read_with(vcx, |v, _| v.workspace());
    assert!(ws.borrow().flags().is_some_and(|f| f.dirty), "a draft");
    click_node(vcx, "Button", "Deck, 1");
    redraw(vcx);
    assert!(ws.borrow().prompt().is_some(), "the prompt");
    let up = |name: &str| tf("settingsRedesign.roles.moveUpNamed", &[("name", name)]);
    assert!(tree_now(vcx).has("Button", &up("Crew")), "Crew stays open");
    let _ = ws.borrow_mut().discard();
    redraw(vcx);
    redraw(vcx);
    assert!(tree_now(vcx).has("Button", &up("Deck")), "Deck opens");
}

// ---- search ----

#[gpui::test]
fn search_result_inside_closed_group_opens_it_and_rings(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let anchor = roles::perm_anchor(dilla_client::features::roles::perm::PermKey::Kick);
    let w = window_of(vcx);
    vcx.update(|window, cx| {
        dilla_desktop::screens::settings_host::prepare_anchor(
            SectionId::Server(ServerSection::Roles),
            anchor,
            w,
            cx,
        );
        dilla_desktop::screens::settings_reveal::request(window.window_handle(), anchor, cx);
    });
    redraw(vcx);
    redraw(vcx);
    assert_eq!(expanded(vcx, &header("moderation", &of(0, 11))), Some(true));
    assert!(tree_now(vcx).has("Switch", t("perm.kick")));
    assert_eq!(
        vcx.update(|_, cx| dilla_desktop::screens::settings_reveal::pending(w, cx)),
        Some(anchor),
        "the reveal is on its way to the row"
    );
    assert!(
        vcx.debug_bounds(Box::leak(
            format!("settings-anchor-{anchor}").into_boxed_str()
        ))
        .is_some(),
        "the row is the reveal target"
    );
}

// ---- layout and accessibility ----

#[gpui::test]
fn roles_layout_220_list_24_gap(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let tree = tree_now(vcx);
    let crew = tree
        .find("Button", "Crew, 2")
        .and_then(|n| n.bounds)
        .expect("Crew");
    assert!(crew[2] <= 220.5, "the list is 220 wide: {crew:?}");
    let general = tree
        .find("Button", &header("general", &of(0, 9)))
        .and_then(|n| n.bounds)
        .expect("General");
    // The accordion's 1px edge, then its header.
    let gap = general[0] - (crew[0] + 220.0) - 1.0;
    assert!((gap - 24.0).abs() <= 1.0, "24 apart: {gap}");
}

#[gpui::test]
fn roles_a11y_lint_clean(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    assert_eq!(tree_now(vcx).lint(), Vec::new());
    let walk = tab_walk(vcx);
    let at = |name: &str| {
        walk.iter()
            .position(|n| n == name)
            .unwrap_or_else(|| panic!("{name} in {walk:?}"))
    };
    let crew = at("Crew, 2");
    let deck = at("Deck, 1");
    let down = at(&tf(
        "settingsRedesign.roles.moveDownNamed",
        &[("name", "Crew")],
    ));
    let name = at(t("roles.editor.name"));
    let general = at(&header("general", &of(0, 9)));
    let view = at(t("perm.view"));
    let moderation = at(&header("moderation", &of(0, 11)));
    let expand = at(t("settingsRedesign.roles.expandAll"));
    assert!(
        crew < deck && deck < down && down < name && name < expand && expand < general,
        "{walk:?}"
    );
    assert!(general < view && view < moderation, "{walk:?}");
}
