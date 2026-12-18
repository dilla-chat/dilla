//! Task 19: Self-service roles (README §4). "Your roles", then for managers "Roles members can give themselves" and "Role
//! panel", each with its note; the role panel's reaction fields, its Bot channel and the action row "Post role panel".
//! A member with nothing offered reads "No roles are self-service yet.". Every choice saves at once.

use std::cell::RefCell;
use std::rc::Rc;

use dilla_client::state::AppState;
use dilla_client::state::roles::{CommunityAccess, RoleSummary, SelfRole};
use dilla_desktop::router::ServerSection;
use dilla_desktop::strings::{t, tf};
use gpui::{TestAppContext, VisualTestContext};

use crate::frame_app::{focused, lone_server_view, press, redraw, server_with};
use crate::support::{COMMUNITY, click_node, says, tree_now};

const CREW: [u8; 16] = [21; 16];
const DECK: [u8; 16] = [22; 16];

fn role(id: [u8; 16], name: &str, position: u32) -> RoleSummary {
    RoleSummary {
        id,
        name: name.into(),
        color: 0x5A_A8E6,
        position,
        hoist: false,
        mentionable: false,
        allow: 0,
        deny: 0,
        members: 0,
    }
}

/// Midgard with Crew offered (and chosen by the viewer) and Deck not offered; `manager` holds Manage roles.
fn midgard(manager: bool, offered: bool) -> AppState {
    let mut s = server_with(CommunityAccess {
        loaded: true,
        owner: manager,
        manage_roles: manager,
        top: if manager { u32::MAX } else { 1 },
        everyone_id: Some([0; 16]),
        ..CommunityAccess::default()
    });
    s.roles.roles.insert(
        COMMUNITY,
        vec![
            role([0; 16], "@everyone", 0),
            role(DECK, "Deck", 1),
            role(CREW, "Crew", 2),
        ],
    );
    s.roles.self_roles.insert(
        COMMUNITY,
        if offered {
            vec![SelfRole {
                id: CREW,
                name: "Crew".into(),
                position: 2,
                self_selected: true,
            }]
        } else {
            Vec::new()
        },
    );
    s
}

fn open(cx: &mut TestAppContext, state: AppState) -> &mut VisualTestContext {
    let (_view, vcx, _) = lone_server_view(cx, COMMUNITY, Some(ServerSection::SelfRoles), state);
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(2000.0)));
    redraw(vcx);
    vcx
}

fn record(vcx: &mut VisualTestContext) -> Rc<RefCell<Vec<String>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let w = vcx.update(|window, _| window.window_handle().window_id());
    let c = calls.clone();
    vcx.update(|_, cx| {
        dilla_desktop::screens::members::self_roles::record_calls_for_tests(w, c, cx)
    });
    calls
}

fn hex(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// The names Tab reaches, in order, over 60 presses (two switches share a role's name, so a repeat is no end).
fn tab_walk(vcx: &mut VisualTestContext) -> Vec<String> {
    let mut walk: Vec<String> = Vec::new();
    for _ in 0..60 {
        press(vcx, "tab");
        if let Some((_, n)) = focused(vcx) {
            walk.push(n);
        }
    }
    walk
}

/// Whether a group heading reads `key`'s copy (the intro shares a heading's words).
fn heading(tree: &dilla_parity::a11y::Tree, key: &str) -> bool {
    tree.has("Heading", t(key))
}

#[gpui::test]
fn self_roles_groups_and_notes(cx: &mut TestAppContext) {
    let vcx = open(cx, midgard(true, true));
    let tree = tree_now(vcx);
    for key in [
        "settingsRedesign.selfRoles.intro",
        "settingsRedesign.selfRoles.offerNote",
        "settingsRedesign.selfRoles.panelNote",
        "settingsRedesign.selfRoles.channel",
    ] {
        assert!(says(&tree, t(key)), "{key}");
    }
    for key in [
        "settingsRedesign.selfRoles.group.yours",
        "settingsRedesign.selfRoles.group.offer",
        "settingsRedesign.selfRoles.group.panel",
    ] {
        assert!(heading(&tree, key), "{key}");
    }
    let y = |key: &str| {
        tree.nodes
            .iter()
            .find(|n| n.role == "Heading" && n.name() == Some(t(key)))
            .and_then(|n| n.bounds)
            .map(|b| b[1])
            .unwrap_or_else(|| panic!("{key}"))
    };
    assert!(
        y("settingsRedesign.selfRoles.group.yours") < y("settingsRedesign.selfRoles.group.offer")
            && y("settingsRedesign.selfRoles.group.offer")
                < y("settingsRedesign.selfRoles.group.panel"),
        "in that order"
    );
    // The reaction field is the small 72-wide one, named for its role.
    assert!(tree.has(
        "TextInput",
        &tf("botCommand.rolepanel.emojiFor", &[("role", "Crew")])
    ));
    let selector: &'static str =
        Box::leak(format!("self-roles-reaction-{}", hex(&CREW)).into_boxed_str());
    let field = vcx.debug_bounds(selector).expect("the reaction field");
    assert!(
        (f32::from(field.size.width) - 72.0).abs() <= 0.5,
        "{field:?}"
    );
}

#[gpui::test]
fn member_empty_state(cx: &mut TestAppContext) {
    let vcx = open(cx, midgard(false, false));
    let tree = tree_now(vcx);
    assert!(says(&tree, t("settingsRedesign.selfRoles.empty")));
    assert!(heading(&tree, "settingsRedesign.selfRoles.group.yours"));
    assert!(
        !heading(&tree, "settingsRedesign.selfRoles.group.offer"),
        "not a manager"
    );
    assert!(!heading(&tree, "settingsRedesign.selfRoles.group.panel"));
}

/// A switch saves at once, with the same call the old checkboxes made.
#[gpui::test]
fn offer_toggle_saves_at_once_same_call(cx: &mut TestAppContext) {
    let vcx = open(cx, midgard(true, true));
    let calls = record(vcx);
    let tree = tree_now(vcx);
    // Deck in the offer list (Crew is in both lists: the offer's Crew is the second "Crew" switch).
    assert!(tree.has("Switch", "Deck"));
    click_node(vcx, "Switch", "Deck");
    redraw(vcx);
    assert_eq!(
        *calls.borrow(),
        vec![format!("configure {},{}", hex(&CREW), hex(&DECK))]
    );
    // My own choice: Crew off.
    let mine = tree
        .nodes
        .iter()
        .filter(|n| n.role == "Switch" && n.name() == Some("Crew"))
        .map(crate::support::centre_of)
        .next()
        .expect("my Crew");
    vcx.simulate_click(
        gpui::point(gpui::px(mine.0), gpui::px(mine.1)),
        gpui::Modifiers::none(),
    );
    redraw(vcx);
    assert_eq!(
        calls.borrow().last().cloned(),
        Some(format!("select {} off", hex(&CREW)))
    );
}

#[gpui::test]
fn post_role_panel_is_an_action_row_reachable_by_keyboard(cx: &mut TestAppContext) {
    let vcx = open(cx, midgard(true, true));
    let post = t("settingsRedesign.selfRoles.post");
    // Without a ready Bot the button is drawn and named, and off.
    let tree = tree_now(vcx);
    assert!(tree.find("Button", post).is_some_and(|b| b.disabled), "off");
    // With a ready Bot holding the Roles capability, Tab reaches it.
    let mut state = midgard(true, true);
    state.bot_admin.installation.insert(
        COMMUNITY,
        dilla_client::state::bot_admin::Installation {
            id: [4; 16],
            state: 3,
            revision: 1,
            user_id: None,
            capabilities: 4,
            updated_at: 0,
            restart_requested: 0,
            restart_handled: 0,
            version: None,
            music_volume: 50,
            music_idle_minutes: 15,
        },
    );
    let vcx = open(cx, state);
    assert!(
        tab_walk(vcx).iter().any(|n| n == post),
        "Tab reaches {post:?}"
    );
    assert!(
        vcx.debug_bounds("settings-row-panel-post").is_some(),
        "an action row"
    );
    for _ in 0..60 {
        if focused(vcx).is_some_and(|(_, n)| n == post) {
            break;
        }
        press(vcx, "tab");
    }
    assert_eq!(focused(vcx).map(|(_, n)| n), Some(post.to_owned()));
    // Enter on the focused button posts: without emojis it says what is missing, and sends nothing.
    press(vcx, "enter");
    redraw(vcx);
    assert!(says(&tree_now(vcx), t("admin.bot.rolePanel.invalid")));
}

#[gpui::test]
fn self_roles_a11y_lint_clean(cx: &mut TestAppContext) {
    let vcx = open(cx, midgard(true, true));
    assert_eq!(tree_now(vcx).lint(), Vec::new());
    let walk = tab_walk(vcx);
    let at = |name: &str| walk.iter().position(|n| n == name);
    let first_crew = at("Crew").expect("Crew");
    let deck = at("Deck").expect("Deck");
    let channel = at(t("settingsRedesign.selfRoles.channel")).expect("the channel");
    assert!(first_crew < deck && deck < channel, "{walk:?}");
    let vcx = open(cx, midgard(false, false));
    assert_eq!(tree_now(vcx).lint(), Vec::new());
}
