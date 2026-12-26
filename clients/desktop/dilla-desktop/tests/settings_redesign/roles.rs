//! Task 18: Roles as accordions (README §8b, METRICS.md §6). The list highest first and @everyone last; the editor's
//! header with Move up, Move down and Delete role; Name and display, then the "Permissions" bar (Expand all / Collapse
//! all) and four permission accordions whose headers are buttons named by title and live summary. The open groups are
//! kept while the settings stay open; the name is a draft the settings guard holds; a search result opens its group.

use std::cell::RefCell;
use std::rc::Rc;

use dilla_client::features::roles::perm::PermKey;
use dilla_client::state::AppState;
use dilla_client::state::roles::{CommunityAccess, RoleSummary};
use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::members::roles::{self, RolesView};
use dilla_desktop::screens::settings_host::Dest;
use dilla_desktop::slots::SectionId;
use dilla_desktop::strings::{t, tf};
use dilla_desktop_ui::components::settings::row::RowStatus;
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
    open_with(cx, midgard())
}

fn open_with(cx: &mut TestAppContext, state: AppState) -> (View, &mut VisualTestContext) {
    let (view, vcx, _) = lone_server_view(cx, COMMUNITY, Some(ServerSection::Roles), state);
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
/// closed group's rows are not in the tab order; the header is at least 48 high.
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
    // The settings closed and opened anew in the same window: the default.
    vcx.update(|window, cx| {
        window.replace_root(cx, |window, cx| {
            dilla_desktop::screens::server_settings::ServerSettingsView::new(
                COMMUNITY,
                std::sync::Arc::new(midgard()),
                None,
                dilla_desktop::screens::shell::Clock::Fixed {
                    now: 1_800_000_000,
                    utc: true,
                },
                Some(ServerSection::Roles),
                window,
                cx,
            )
        });
    });
    redraw(vcx);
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

fn hexed(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

const MAST: [u8; 16] = [23; 16];

/// Midgard with Mast over Crew, so Deck moved up is still movable both ways.
fn with_mast() -> AppState {
    let mut s = midgard();
    s.roles
        .roles
        .get_mut(&COMMUNITY)
        .expect("roles")
        .push(role(MAST, "Mast", 0x00_0000, 3, 0));
    s
}

/// Tab reaches "Move Deck up", Enter moves it (the list reorders) with the focus kept on the button; a second press
/// while the move is on its way is not sent; Delete opens the confirm.
#[gpui::test]
fn move_and_delete_reachable_by_keyboard(cx: &mut TestAppContext) {
    let (view, vcx) = open_with(cx, with_mast());
    let w = window_of(vcx);
    let calls = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| roles::record_calls_for_tests(w, calls.clone(), cx));
    click_node(vcx, "Button", "Deck, 1");
    redraw(vcx);
    let up = tf("settingsRedesign.roles.moveUpNamed", &[("name", "Deck")]);
    tab_to(vcx, &up);
    press(vcx, "enter");
    press(vcx, "enter");
    assert_eq!(
        *calls.borrow(),
        vec![format!("up {}", hexed(&DECK))],
        "one move at a time"
    );
    // The move lands: Deck over Crew.
    let mut moved = with_mast();
    for r in moved.roles.roles.get_mut(&COMMUNITY).expect("roles") {
        if r.id == DECK {
            r.position = 2;
        } else if r.id == CREW {
            r.position = 1;
        }
    }
    view.update(vcx, |v, cx| v.set_state(std::sync::Arc::new(moved), cx));
    vcx.update(|_, cx| roles::finish_move_for_tests(w, None, "Deck", cx));
    redraw(vcx);
    let tree = tree_now(vcx);
    let y = |name: &str| {
        tree.find("Button", name)
            .and_then(|n| n.bounds)
            .map(|b| b[1])
            .unwrap_or_else(|| panic!("{name}"))
    };
    assert!(y("Deck, 1") < y("Crew, 2"), "the list reorders");
    assert_eq!(
        focused(vcx).map(|(_, n)| n),
        Some(up.clone()),
        "the focus stays"
    );
    press(vcx, "enter");
    assert_eq!(calls.borrow().len(), 2, "the next press goes");
    let delete = tf("settingsRedesign.roles.deleteNamed", &[("name", "Deck")]);
    tab_to(vcx, &delete);
    press(vcx, "enter");
    redraw(vcx);
    assert!(says(
        &tree_now(vcx),
        &tf("roles.deleteTitle", &[("name", "Deck")])
    ));
}

/// A failed move says so; the next move that lands takes the line away.
#[gpui::test]
fn a_landed_move_clears_a_failed_ones_line(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let w = window_of(vcx);
    let calls = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| roles::record_calls_for_tests(w, calls.clone(), cx));
    click_node(vcx, "Button", "Deck, 1");
    redraw(vcx);
    click_node(
        vcx,
        "Button",
        &tf("settingsRedesign.roles.moveUpNamed", &[("name", "Deck")]),
    );
    vcx.update(|_, cx| roles::finish_move_for_tests(w, Some("E_GONE"), "Deck", cx));
    redraw(vcx);
    let failed = tf("roles.error.move", &[("name", "Deck"), ("code", "E_GONE")]);
    assert!(says(&tree_now(vcx), &failed));
    click_node(
        vcx,
        "Button",
        &tf("settingsRedesign.roles.moveUpNamed", &[("name", "Deck")]),
    );
    assert_eq!(
        calls.borrow().len(),
        2,
        "a failed move lets the next one go"
    );
    vcx.update(|_, cx| roles::finish_move_for_tests(w, None, "Deck", cx));
    redraw(vcx);
    assert!(!says(&tree_now(vcx), &failed));
    // A refusal that came after a failed move is not the move's: a landed move leaves it.
    let up = tf("settingsRedesign.roles.moveUpNamed", &[("name", "Deck")]);
    click_node(vcx, "Button", &up);
    vcx.update(|_, cx| roles::finish_move_for_tests(w, Some("E_GONE"), "Deck", cx));
    click_node(vcx, "Switch", t("serverSettings.roles.menu.hoist"));
    vcx.update(|_, cx| {
        assert!(roles::answer_save_for_tests(w, Some("E_X"), cx));
    });
    redraw(vcx);
    let refused = tf("roles.error.other", &[("code", "E_X")]);
    assert!(says(&tree_now(vcx), &refused));
    click_node(vcx, "Button", &up);
    vcx.update(|_, cx| roles::finish_move_for_tests(w, None, "Deck", cx));
    redraw(vcx);
    assert!(says(&tree_now(vcx), &refused), "not the move's line");
    redraw(vcx);
    assert!(!says(&tree_now(vcx), &failed));
}

/// server-05b-roles-all-open.png (METRICS.md, Colour swatch): the Colour row is one row, its label over the hint
/// "Shown on names and in the member list" on the left and the swatches on the right, ending with "no colour", which
/// clears the role's colour. The header's danger button reads "Delete role".
#[gpui::test]
fn the_colour_row_is_inline_with_its_hint_and_a_no_colour_swatch(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let tree = tree_now(vcx);
    let label = tree
        .find("Label", t("roles.editor.color"))
        .expect("the Colour row");
    let hint = vcx.update(|window, _| {
        let update = window.a11y_tree_update().expect("accessibility is on");
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(t("roles.editor.color")) && n.description().is_some())
            .and_then(|(_, n)| n.description().map(str::to_owned))
    });
    assert_eq!(
        hint.as_deref(),
        Some(t("settingsRedesign.roles.colourHint")),
        "the hint under the label"
    );
    let text = label.bounds.expect("drawn");
    let radios: Vec<_> = tree.by_role("RadioButton").collect();
    assert_eq!(radios.len(), 7, "six colours and no colour");
    assert_eq!(
        radios[6].name(),
        Some(t("roles.color.none")),
        "no colour last"
    );
    for r in &radios {
        let b = r.bounds.expect("drawn");
        assert!(
            b[0] > text[0] + 300.0,
            "right of the text: {b:?} vs {text:?}"
        );
        assert!(
            b[1] >= text[1] - 20.0 && b[1] + b[3] <= text[1] + text[3] + 20.0,
            "on the text's line, not under it: {b:?} vs {text:?}"
        );
        assert!(
            (b[2] - 22.0).abs() < 0.5 && (b[3] - 22.0).abs() < 0.5,
            "22 x 22: {b:?}"
        );
    }
    // The button reads "Delete role"; a screen reader hears which role it deletes.
    assert!(
        tree.has(
            "Button",
            &tf("settingsRedesign.roles.deleteNamed", &[("name", "Crew")])
        ),
        "named for the role"
    );
    assert_eq!(t("settingsRedesign.roles.delete"), "Delete role");

    // No colour clears it.
    let w = window_of(vcx);
    let calls = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| roles::record_calls_for_tests(w, calls.clone(), cx));
    click_node(vcx, "RadioButton", t("roles.color.none"));
    assert_eq!(
        calls.borrow().as_slice(),
        [format!("save {} patch", hexed(&CREW))],
        "one save of the colour"
    );
}

/// Whether the button named `name` is drawn disabled.
fn disabled(vcx: &mut VisualTestContext, name: &str) -> bool {
    tree_now(vcx)
        .find("Button", name)
        .unwrap_or_else(|| {
            let buttons: Vec<_> = tree_now(vcx)
                .by_role("Button")
                .filter_map(|n| n.name().map(str::to_owned))
                .collect();
            panic!("{name} among {buttons:?}")
        })
        .disabled
}

/// Move up is off for the top role, Move down for the last movable one; for a manager who does not own the server a
/// role at their rank is locked (both off) and one below it never moves over it. (Without Manage roles Roles is not
/// offered at all.) The visible Delete label reads "Delete role", as the design's header does.
#[gpui::test]
fn move_buttons_follow_rank_and_authority(cx: &mut TestAppContext) {
    let up = |n: &str| tf("settingsRedesign.roles.moveUpNamed", &[("name", n)]);
    let down = |n: &str| tf("settingsRedesign.roles.moveDownNamed", &[("name", n)]);
    let (_view, vcx) = open(cx);
    assert!(disabled(vcx, &up("Crew")), "the top role");
    assert!(!disabled(vcx, &down("Crew")));
    assert!(says(
        &tree_now(vcx),
        &tf("settingsRedesign.roles.deleteNamed", &[("name", "Crew")])
    ));
    click_node(vcx, "Button", "Deck, 1");
    redraw(vcx);
    assert!(!disabled(vcx, &up("Deck")));
    assert!(disabled(vcx, &down("Deck")), "the last movable role");

    // A manager ranked at Crew: Crew is locked.
    let mut ranked = midgard();
    ranked.communities[0].owner = dilla_client::state::UserId([2; 16]);
    ranked.roles.access.insert(
        COMMUNITY,
        CommunityAccess {
            loaded: true,
            manage_roles: true,
            top: 2,
            everyone_id: Some([0; 16]),
            ..CommunityAccess::default()
        },
    );
    let (_view, vcx) = open_with(cx, ranked);
    assert!(disabled(vcx, &up("Crew")), "locked");
    assert!(disabled(vcx, &down("Crew")), "locked");

    // Below my rank Deck is my only movable role: it moves neither way (never over my own).
    click_node(vcx, "Button", "Deck, 1");
    redraw(vcx);
    assert!(
        disabled(vcx, &up("Deck")),
        "a non-owner never moves a role over their own"
    );
    assert!(disabled(vcx, &down("Deck")));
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
    let tagged = |vcx: &mut VisualTestContext, key: &str| {
        vcx.debug_bounds(Box::leak(
            format!("settings-row-perm-{key}-tag-neutral").into_boxed_str(),
        ))
        .is_some()
    };
    let description = |vcx: &mut VisualTestContext, key: &str| {
        let label = t(&format!("perm.{key}"));
        vcx.update(|window, _| {
            window
                .a11y_tree_update()
                .expect("accessibility is on")
                .nodes
                .iter()
                .find(|(_, n)| n.label() == Some(label) && n.description().is_some())
                .and_then(|(_, n)| n.description().map(str::to_owned))
        })
    };
    // Manage nicknames is the one permission nothing enforces. The tag and its hint are the row's (its description:
    // "No effect yet. Kept for later. …").
    assert!(tagged(vcx, "nicknames"), "tagged, not in the accent");
    assert_eq!(
        description(vcx, "nicknames").as_deref(),
        Some(
            format!(
                "{}. {}",
                t("settingsRedesign.roles.noEffect"),
                t("settingsRedesign.roles.noEffectHint")
            )
            .as_str()
        )
    );
    // The server and the apps act on these four, so each row carries no tag and says what the permission does.
    for key in ["manageMessages", "auditLog", "mute", "move"] {
        assert!(!tagged(vcx, key), "{key} has an effect");
        assert_eq!(
            description(vcx, key).as_deref(),
            Some(t(&format!("perm.{key}.hint"))),
            "{key}"
        );
    }
}

#[gpui::test]
fn failed_permission_in_closed_group_marks_header(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let w = window_of(vcx);
    vcx.update(|_, cx| {
        dilla_desktop::screens::settings_status::mark_failed(
            w,
            roles::row_key(&CREW, PermKey::Kick),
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

fn row_status(vcx: &mut VisualTestContext, role: &[u8; 16], key: PermKey) -> RowStatus {
    let w = window_of(vcx);
    let row = roles::row_key(role, key);
    vcx.update(|_, cx| dilla_desktop::screens::settings_status::status(w, row, cx))
}

fn answer(vcx: &mut VisualTestContext, failed: Option<&str>) {
    let w = window_of(vcx);
    assert!(
        vcx.update(|_, cx| roles::answer_save_for_tests(w, failed, cx)),
        "a save was waiting"
    );
    redraw(vcx);
}

fn recording(vcx: &mut VisualTestContext) -> Rc<RefCell<Vec<String>>> {
    let w = window_of(vcx);
    let calls = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| roles::record_calls_for_tests(w, calls.clone(), cx));
    calls
}

/// A switch saves at once through the queue: a failure puts it back (the summary counts it off) with Try again, which
/// sends it again; a success says Saved.
#[gpui::test]
fn a_failed_permission_goes_back_and_try_again_resends(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let calls = recording(vcx);
    click_node(vcx, "Switch", t("perm.send"));
    redraw(vcx);
    let send = PermKey::Send.bit();
    assert_eq!(
        *calls.borrow(),
        vec![format!("save {} allow={send}", hexed(&CREW))]
    );
    assert!(
        tree_now(vcx).has("Button", &header("general", &of(1, 9))),
        "shown on"
    );
    answer(vcx, Some("E_BUSY"));
    assert!(matches!(
        row_status(vcx, &CREW, PermKey::Send),
        RowStatus::Failed { .. }
    ));
    assert!(
        tree_now(vcx).has("Button", &header("general", &of(0, 9))),
        "back to off"
    );
    click_node(vcx, "Button", t("settingsRedesign.row.retry"));
    redraw(vcx);
    assert_eq!(calls.borrow().len(), 2, "Try again sends it again");
    assert_eq!(
        calls.borrow()[1],
        format!("save {} allow={send}", hexed(&CREW))
    );
    assert!(tree_now(vcx).has("Button", &header("general", &of(1, 9))));
    answer(vcx, None);
    assert!(matches!(
        row_status(vcx, &CREW, PermKey::Send),
        RowStatus::Saved { .. }
    ));
}

/// A failed row is its role's: on Deck the same permission is idle, with no Try again.
#[gpui::test]
fn a_failed_row_belongs_to_its_role(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let _calls = recording(vcx);
    click_node(vcx, "Switch", t("perm.send"));
    redraw(vcx);
    answer(vcx, Some("E_BUSY"));
    assert!(matches!(
        row_status(vcx, &CREW, PermKey::Send),
        RowStatus::Failed { .. }
    ));
    click_node(vcx, "Button", "Deck, 1");
    redraw(vcx);
    assert!(matches!(
        row_status(vcx, &DECK, PermKey::Send),
        RowStatus::Idle
    ));
    assert!(!tree_now(vcx).has("Button", t("settingsRedesign.row.retry")));
}

/// Review I2: A fails, B (queued behind it) saves with B alone, and A tried again carries B too: nothing is undone.
#[gpui::test]
fn a_retry_never_undoes_a_later_save(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let calls = recording(vcx);
    click_node(vcx, "Switch", t("perm.send"));
    click_node(vcx, "Switch", t("perm.pin"));
    redraw(vcx);
    let (send, pin) = (PermKey::Send.bit(), PermKey::Pin.bit());
    assert_eq!(calls.borrow().len(), 1, "Pin waits for Send");
    answer(vcx, Some("E_BUSY"));
    assert_eq!(
        calls.borrow()[1],
        format!("save {} allow={pin}", hexed(&CREW)),
        "Pin goes without the failed Send"
    );
    assert!(
        tree_now(vcx).has("Button", &header("general", &of(1, 9))),
        "Pin stays shown on while it goes"
    );
    answer(vcx, None);
    click_node(vcx, "Button", t("settingsRedesign.row.retry"));
    redraw(vcx);
    assert_eq!(
        calls.borrow()[2],
        format!("save {} allow={}", hexed(&CREW), send | pin),
        "Send tried again keeps Pin"
    );
    answer(vcx, None);
    assert!(tree_now(vcx).has("Button", &header("general", &of(2, 9))));
}

/// Midgard with Crew's allow at `allow`, or without Crew.
fn crew_at(allow: Option<u32>) -> std::sync::Arc<AppState> {
    let mut s = midgard();
    let roles = s.roles.roles.get_mut(&COMMUNITY).expect("roles");
    match allow {
        Some(a) => roles
            .iter_mut()
            .filter(|r| r.id == CREW)
            .for_each(|r| r.allow = a),
        None => roles.retain(|r| r.id != CREW),
    }
    std::sync::Arc::new(s)
}

fn applied(vcx: &mut VisualTestContext) -> usize {
    let w = window_of(vcx);
    vcx.update(|_, cx| roles::applied_for_tests(w, cx))
}

/// Re-review 2 (a): Send saved and shown by the state, then turned off by someone else: a later Pin never sends Send on
/// again, even with no draw between the two states.
#[gpui::test]
fn a_later_save_never_undoes_an_outside_change(cx: &mut TestAppContext) {
    let (view, vcx) = open(cx);
    let calls = recording(vcx);
    let (send, pin) = (PermKey::Send.bit(), PermKey::Pin.bit());
    click_node(vcx, "Switch", t("perm.send"));
    answer(vcx, None);
    view.update(vcx, |v, cx| {
        v.set_state(crew_at(Some(send)), cx);
        v.set_state(crew_at(Some(0)), cx);
    });
    assert_eq!(applied(vcx), 0, "the state showed it: forgotten");
    redraw(vcx);
    click_node(vcx, "Switch", t("perm.pin"));
    redraw(vcx);
    assert_eq!(
        calls.borrow().last().cloned(),
        Some(format!("save {} allow={pin}", hexed(&CREW)))
    );
}

/// (b) Send on, then off, both acked back to back with no draw between: the off replaces the on, so nothing is left
/// to lay over the state (without the replace the on would stay and be sent with the next save).
#[gpui::test]
fn on_then_off_leaves_nothing_behind(cx: &mut TestAppContext) {
    let (_view, vcx) = open(cx);
    let calls = recording(vcx);
    let pin = PermKey::Pin.bit();
    click_node(vcx, "Switch", t("perm.send"));
    click_node(vcx, "Switch", t("perm.send"));
    assert_eq!(calls.borrow().len(), 1, "the off waits for the on");
    let w = window_of(vcx);
    vcx.update(|_, cx| {
        assert!(roles::answer_save_for_tests(w, None, cx));
        assert_eq!(roles::applied_for_tests(w, cx), 1, "the on, not yet shown");
        assert!(roles::answer_save_for_tests(w, None, cx));
        assert_eq!(roles::applied_for_tests(w, cx), 0, "the off replaced it");
    });
    assert_eq!(calls.borrow()[1], format!("save {} allow=0", hexed(&CREW)));
    redraw(vcx);
    click_node(vcx, "Switch", t("perm.pin"));
    redraw(vcx);
    assert_eq!(
        calls.borrow().last().cloned(),
        Some(format!("save {} allow={pin}", hexed(&CREW)))
    );
}

/// The state shows Send while its save is on its way, someone turns it off, then the ack lands: the ack lays nothing
/// over the state, so a later Pin never sends Send on again.
#[gpui::test]
fn an_ack_after_an_outside_flip_lays_nothing_over_the_state(cx: &mut TestAppContext) {
    let (view, vcx) = open(cx);
    let calls = recording(vcx);
    let (send, pin) = (PermKey::Send.bit(), PermKey::Pin.bit());
    click_node(vcx, "Switch", t("perm.send"));
    view.update(vcx, |v, cx| {
        v.set_state(crew_at(Some(send)), cx);
        v.set_state(crew_at(Some(0)), cx);
    });
    let w = window_of(vcx);
    vcx.update(|_, cx| {
        assert!(roles::answer_save_for_tests(w, None, cx));
        assert_eq!(roles::applied_for_tests(w, cx), 0);
    });
    redraw(vcx);
    click_node(vcx, "Switch", t("perm.pin"));
    redraw(vcx);
    assert_eq!(
        calls.borrow().last().cloned(),
        Some(format!("save {} allow={pin}", hexed(&CREW)))
    );
}

/// (c) A role that goes takes its saved bits with it; a save still queued for it goes nowhere and leaves its row idle.
#[gpui::test]
fn a_deleted_role_takes_its_saves_with_it(cx: &mut TestAppContext) {
    let (view, vcx) = open(cx);
    let calls = recording(vcx);
    click_node(vcx, "Switch", t("perm.send"));
    answer(vcx, None);
    assert_eq!(applied(vcx), 1);
    click_node(vcx, "Switch", t("perm.view"));
    click_node(vcx, "Switch", t("perm.pin"));
    assert_eq!(calls.borrow().len(), 2, "Pin waits behind View");
    view.update(vcx, |v, cx| v.set_state(crew_at(None), cx));
    assert_eq!(applied(vcx), 0, "Crew went");
    answer(vcx, None);
    assert_eq!(
        calls.borrow().len(),
        2,
        "Pin is never sent for a role that went"
    );
    assert!(matches!(
        row_status(vcx, &CREW, PermKey::Pin),
        RowStatus::Idle
    ));
}

/// Review minor: Save in the unsaved-name prompt saves the name and opens the role that was chosen.
#[gpui::test]
fn save_in_the_name_prompt_opens_the_chosen_role(cx: &mut TestAppContext) {
    let (view, vcx) = open(cx);
    let calls = recording(vcx);
    type_into(vcx, t("roles.editor.name"), " hands");
    redraw(vcx);
    let ws = view.read_with(vcx, |v, _| v.workspace());
    click_node(vcx, "Button", "Deck, 1");
    redraw(vcx);
    assert!(ws.borrow().prompt().is_some(), "the prompt");
    ws.borrow_mut().save();
    redraw(vcx);
    redraw(vcx);
    assert_eq!(
        calls.borrow().first().cloned(),
        Some(format!("save {} patch", hexed(&CREW))),
        "the name is saved"
    );
    let up = tf("settingsRedesign.roles.moveUpNamed", &[("name", "Deck")]);
    assert!(tree_now(vcx).has("Button", &up), "Deck opens");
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

/// Task 21 (the parked cross-server reveal): a row of a server's Roles asked for from outside that server's settings
/// (from the shell, from the user settings, from another server's settings) opens its group once the server's settings
/// are built, not before (building them resets the open groups).
#[gpui::test]
fn a_row_asked_for_from_outside_opens_its_group(cx: &mut TestAppContext) {
    use crate::frame_app::{ctrl_comma, screen, server_view, shell_app};
    use dilla_desktop::router::Route;
    let anchor = roles::perm_anchor(PermKey::Kick);
    let moderation = t("settingsRedesign.roles.group.moderation");
    let open_of = |vcx: &mut VisualTestContext| {
        tree_now(vcx)
            .nodes
            .iter()
            .find(|n| {
                n.role == "Button"
                    && n.name()
                        .is_some_and(|name| name.starts_with(&format!("{moderation}, ")))
            })
            .and_then(|n| n.expanded)
    };
    for from in ["shell", "user settings", "another server"] {
        let (app, vcx) = shell_app(cx);
        vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(2400.0)));
        let community = app.read_with(vcx, |a, cx| {
            a.shell()
                .expect("the shell")
                .read(cx)
                .slot_cx()
                .state
                .communities[0]
                .id
        });
        match from {
            "user settings" => ctrl_comma(vcx),
            "another server" => {
                // Another server's settings show (a server the fixture does not hold: its settings still open).
                let other = Route::ServerSettings {
                    community: dilla_client::state::CommunityId([0x42; 16]),
                    section: Some(ServerSection::Overview),
                };
                app.update_in(vcx, |a, window, cx| a.open_route(&other, window, cx));
                vcx.run_until_parked();
                assert_eq!(screen(&app, vcx), "server-settings");
            }
            _ => {}
        }
        let route = Route::ServerSettings {
            community,
            section: Some(ServerSection::Roles),
        };
        app.update_in(vcx, |a, window, cx| {
            a.open_route_at(&route, Some(anchor), window, cx)
        });
        for _ in 0..4 {
            redraw(vcx);
        }
        assert_eq!(screen(&app, vcx), "server-settings", "{from}");
        assert_eq!(
            server_view(&app, vcx).read_with(vcx, |v, _| (v.community(), v.active())),
            (community, Some(ServerSection::Roles)),
            "{from}"
        );
        assert_eq!(open_of(vcx), Some(true), "{from}: the row's group is open");
    }
}
