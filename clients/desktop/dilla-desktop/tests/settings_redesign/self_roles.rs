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
const MAST: [u8; 16] = [23; 16];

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
            role(MAST, "Mast", 3),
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

fn window(vcx: &mut VisualTestContext) -> gpui::WindowId {
    vcx.update(|window, _| window.window_handle().window_id())
}

/// Answers the oldest self-role change on its way.
fn answer(vcx: &mut VisualTestContext, answer: Result<bool, &str>) {
    let w = window(vcx);
    assert!(
        vcx.update(|_, cx| {
            dilla_desktop::screens::members::self_roles::answer_for_tests(w, answer, cx)
        }),
        "a change was on its way"
    );
    redraw(vcx);
}

/// The self-service list now `offered` (Crew chosen by the viewer), as the client's read after a change publishes it.
fn publish_list(
    view: &gpui::Entity<dilla_desktop::screens::server_settings::ServerSettingsView>,
    vcx: &mut VisualTestContext,
    offered: &[([u8; 16], &str)],
) {
    let mut s = midgard(true, true);
    s.roles.self_roles.insert(
        COMMUNITY,
        offered
            .iter()
            .map(|(id, name)| SelfRole {
                id: *id,
                name: (*name).into(),
                position: 2,
                self_selected: *id == CREW,
            })
            .collect(),
    );
    view.update(vcx, |v, cx| v.set_state(std::sync::Arc::new(s), cx));
    redraw(vcx);
}

/// The section with its view, its changes written to the returned log.
fn open_recording(
    cx: &mut TestAppContext,
    state: AppState,
) -> (
    gpui::Entity<dilla_desktop::screens::server_settings::ServerSettingsView>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<String>>>,
) {
    let (view, vcx, _) = lone_server_view(cx, COMMUNITY, Some(ServerSection::SelfRoles), state);
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(2000.0)));
    redraw(vcx);
    let calls = record(vcx);
    (view, vcx, calls)
}

/// The switch named `name` in the group described `group` ("Your roles" or the offer group).
fn switch_in(vcx: &mut VisualTestContext, name: &str, group: &str) -> Option<(f32, f32, bool)> {
    let _ = tree_now(vcx);
    vcx.update(|window, _| {
        let scale = f64::from(window.scale_factor());
        let update = window.a11y_tree_update().expect("accessibility is on");
        update
            .nodes
            .iter()
            .find(|(_, n)| {
                format!("{:?}", n.role()) == "Switch"
                    && n.label() == Some(name)
                    && n.description() == Some(group)
            })
            .map(|(_, n)| {
                let b = n.bounds().expect("bounds");
                (
                    ((b.x0 + b.x1) / 2.0 / scale) as f32,
                    ((b.y0 + b.y1) / 2.0 / scale) as f32,
                    n.is_disabled(),
                )
            })
    })
}

fn click_at(vcx: &mut VisualTestContext, (x, y): (f32, f32)) {
    vcx.simulate_click(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::Modifiers::none(),
    );
}

fn offer_group() -> &'static str {
    t("settingsRedesign.selfRoles.group.offer")
}

/// The Post row's line, if it shows one of `keys`' copy (the row's line is a paragraph beside the button).
fn post_hint(vcx: &mut VisualTestContext) -> Option<String> {
    let tree = tree_now(vcx);
    [
        "settingsRedesign.selfRoles.missing.channel",
        "settingsRedesign.selfRoles.missing.reaction",
        "admin.bot.rolePanel.pending",
        "admin.bot.rolePanel.published",
        "admin.bot.rolePanel.requiresBot",
        "admin.bot.rolePanel.noChannels",
    ]
    .into_iter()
    .map(t)
    .find(|text| tree.has("Paragraph", text))
    .map(str::to_owned)
}

/// Whether some node is described (or named) `text`: a row's failed line is its description.
fn described(vcx: &mut VisualTestContext, text: &str) -> bool {
    let _ = tree_now(vcx);
    vcx.update(|window, _| {
        window
            .a11y_tree_update()
            .expect("accessibility is on")
            .nodes
            .iter()
            .any(|(_, n)| n.description() == Some(text) || n.label() == Some(text))
    })
}

/// Midgard's manager with a ready Bot holding Roles and `general` as its Bot channel.
fn with_panel() -> AppState {
    use dilla_client::state::bot::{BotCatalogView, BotStatus, BotStatusState};
    let mut s = midgard(true, true);
    let general = crate::support::managed_state(COMMUNITY).channels[0].clone();
    let id = general.id;
    s.channels.push(general);
    s.bot_admin.installation.insert(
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
    s.bot.catalogs.insert(
        COMMUNITY,
        BotCatalogView {
            revision: 1,
            commands: Vec::new(),
            status: BotStatus {
                state: BotStatusState::Ready,
                since: None,
            },
            bot_channels: Some(vec![id]),
            bot_user: None,
            fingerprint: None,
        },
    );
    s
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
    answer(vcx, Ok(true));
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
    // Enter on the focused button posts: without a channel it says so in the Post row, and sends nothing.
    press(vcx, "enter");
    redraw(vcx);
    assert_eq!(
        post_hint(vcx).as_deref(),
        Some(t("settingsRedesign.selfRoles.missing.channel"))
    );
}

/// Review (Task 19, 1): A fails, B lands, Try again on A: the list it sends is built from the list as it is now, so B
/// stays.
#[gpui::test]
fn a_retry_keeps_a_change_that_landed_meanwhile(cx: &mut TestAppContext) {
    let (view, vcx, calls) = open_recording(cx, midgard(true, true));
    // A: Deck offered, which fails.
    let (x, y, _) = switch_in(vcx, "Deck", offer_group()).expect("Deck");
    click_at(vcx, (x, y));
    redraw(vcx);
    answer(vcx, Err("E_NETWORK"));
    assert!(described(
        vcx,
        &tf(
            "settingsRedesign.row.failed",
            &[("previous", t("settingsRedesign.row.off"))]
        )
    ));
    // B: Mast offered, which lands; the client's read says Crew and Mast are offered.
    let (x, y, _) = switch_in(vcx, "Mast", offer_group()).expect("Mast");
    click_at(vcx, (x, y));
    redraw(vcx);
    answer(vcx, Ok(true));
    publish_list(&view, vcx, &[(CREW, "Crew"), (MAST, "Mast")]);
    // Try again on A.
    click_node(vcx, "Button", t("settingsRedesign.row.retry"));
    redraw(vcx);
    assert_eq!(
        calls.borrow().last().cloned(),
        Some(format!(
            "configure {},{},{}",
            hex(&CREW),
            hex(&MAST),
            hex(&DECK)
        )),
        "Mast survives the retry"
    );
}

/// Review (Task 19, 2): while a change is on its way the switches are drawn off, so a second click goes nowhere (no
/// change is built from the list the first is changing); they are on again once it answers. (A click that lands before
/// they are drawn off waits its turn: `self_roles`' own `a_change_asked_while_busy_waits_its_turn`.)
#[gpui::test]
fn the_switches_are_off_while_a_change_is_on_its_way(cx: &mut TestAppContext) {
    let (_view, vcx, calls) = open_recording(cx, midgard(true, true));
    let deck = switch_in(vcx, "Deck", offer_group()).expect("Deck");
    let mast = switch_in(vcx, "Mast", offer_group()).expect("Mast");
    click_at(vcx, (deck.0, deck.1));
    redraw(vcx);
    assert!(
        switch_in(vcx, "Mast", offer_group()).is_some_and(|(.., off)| off),
        "the switches are off while it is on its way"
    );
    click_at(vcx, (mast.0, mast.1));
    redraw(vcx);
    assert_eq!(
        calls.borrow().len(),
        1,
        "one at a time: {:?}",
        calls.borrow()
    );
    answer(vcx, Ok(true));
    assert!(
        switch_in(vcx, "Mast", offer_group()).is_some_and(|(.., off)| !off),
        "on again once it answered"
    );
}

/// Review (Task 19, re-review): a change queued behind one on its way is built from the list as it is once that one
/// landed (the newest state, not the last draw's), so it keeps the change that landed; a second ask of the same switch
/// replaces the first.
#[gpui::test]
fn a_queued_change_builds_from_the_newest_list(cx: &mut TestAppContext) {
    let (view, vcx, calls) = open_recording(cx, midgard(true, true));
    click_node(vcx, "Switch", "Deck");
    redraw(vcx);
    let w = window(vcx);
    vcx.update(|_, cx| {
        use dilla_desktop::screens::members::self_roles::offer_for_tests;
        // Mast asked twice while Deck is on its way: the latest ask stands.
        offer_for_tests(w, COMMUNITY, MAST, false, cx);
        offer_for_tests(w, COMMUNITY, MAST, true, cx);
    });
    assert_eq!(calls.borrow().len(), 1, "Mast waits");
    // Deck lands: the client's state says so before its answer comes, with no draw in between.
    let mut s = midgard(true, true);
    s.roles.self_roles.insert(
        COMMUNITY,
        [(CREW, "Crew"), (DECK, "Deck")]
            .iter()
            .map(|(id, name)| SelfRole {
                id: *id,
                name: (*name).into(),
                position: 2,
                self_selected: *id == CREW,
            })
            .collect(),
    );
    view.update(vcx, |v, cx| {
        v.set_state(std::sync::Arc::new(s), cx);
        assert!(dilla_desktop::screens::members::self_roles::answer_for_tests(w, Ok(true), cx));
    });
    redraw(vcx);
    assert_eq!(
        *calls.borrow(),
        vec![
            format!("configure {},{}", hex(&CREW), hex(&DECK)),
            format!("configure {},{},{}", hex(&CREW), hex(&DECK), hex(&MAST)),
        ],
        "Deck stays, and Mast goes once"
    );
}

/// Review (Task 19, drain): a change asked after one answered but before the next draw waits with the queue, and never
/// leaves the switches locked: every change goes, and the switches are on again at the end.
#[gpui::test]
fn a_change_asked_while_draining_never_locks_the_switches(cx: &mut TestAppContext) {
    use dilla_desktop::screens::members::self_roles::{answer_for_tests, offer_for_tests};
    let (_view, vcx, calls) = open_recording(cx, midgard(true, true));
    click_node(vcx, "Switch", "Deck");
    redraw(vcx);
    let w = window(vcx);
    vcx.update(|_, cx| {
        offer_for_tests(w, COMMUNITY, MAST, true, cx);
        // Deck answers: Mast goes on the next draw. Before it, Deck is asked off.
        assert!(answer_for_tests(w, Ok(true), cx));
        offer_for_tests(w, COMMUNITY, DECK, false, cx);
    });
    redraw(vcx);
    assert_eq!(calls.borrow().len(), 2, "Mast went: {:?}", calls.borrow());
    answer(vcx, Ok(true));
    redraw(vcx);
    assert_eq!(
        calls.borrow().len(),
        3,
        "Deck off went: {:?}",
        calls.borrow()
    );
    answer(vcx, Ok(true));
    redraw(vcx);
    assert!(
        switch_in(vcx, "Mast", offer_group()).is_some_and(|(.., off)| !off),
        "the switches are on again"
    );
}

/// Review (Task 19, 2): the read after a change failed: the next change reads the list first.
#[gpui::test]
fn a_failed_read_makes_the_next_change_read_first(cx: &mut TestAppContext) {
    let (_view, vcx, calls) = open_recording(cx, midgard(true, true));
    click_node(vcx, "Switch", "Deck");
    redraw(vcx);
    answer(vcx, Ok(false));
    click_node(vcx, "Switch", "Mast");
    redraw(vcx);
    assert_eq!(calls.borrow().len(), 3, "{:?}", calls.borrow());
    assert_eq!(calls.borrow()[1], "read", "the list is read first");
    answer(vcx, Ok(true));
    click_node(vcx, "Switch", "Deck");
    redraw(vcx);
    assert_ne!(calls.borrow()[3], "read", "read again: no more");
}

/// My own switch failing says so in its row with Try again, which sends the same choice again.
#[gpui::test]
fn a_failed_switch_tries_again(cx: &mut TestAppContext) {
    let (_view, vcx, calls) = open_recording(cx, midgard(true, true));
    let mine =
        switch_in(vcx, "Crew", t("settingsRedesign.selfRoles.group.yours")).expect("my Crew");
    click_at(vcx, (mine.0, mine.1));
    redraw(vcx);
    answer(vcx, Err("E_NETWORK"));
    assert!(described(
        vcx,
        &tf(
            "settingsRedesign.row.failed",
            &[("previous", t("settingsRedesign.row.on"))]
        )
    ));
    click_node(vcx, "Button", t("settingsRedesign.row.retry"));
    redraw(vcx);
    let select = format!("select {} off", hex(&CREW));
    assert_eq!(*calls.borrow(), vec![select.clone(), select]);
    answer(vcx, Ok(true));
    assert!(!described(
        vcx,
        &tf(
            "settingsRedesign.row.failed",
            &[("previous", t("settingsRedesign.row.on"))]
        )
    ));
}

/// A member without Manage roles sees the offered roles only: no offer group, no role panel.
#[gpui::test]
fn a_member_sees_only_the_offered_roles(cx: &mut TestAppContext) {
    let vcx = open(cx, midgard(false, true));
    let tree = tree_now(vcx);
    let switches: Vec<_> = tree
        .by_role("Switch")
        .filter_map(|n| n.name().map(str::to_owned))
        .collect();
    assert_eq!(switches, vec!["Crew".to_owned()], "Crew only");
    assert!(heading(&tree, "settingsRedesign.selfRoles.group.yours"));
    assert!(!heading(&tree, "settingsRedesign.selfRoles.group.offer"));
    assert!(!heading(&tree, "settingsRedesign.selfRoles.group.panel"));
    assert!(!tree.has("Button", t("settingsRedesign.selfRoles.post")));
}

/// The two Crew switches are told apart by their group.
#[gpui::test]
fn the_same_role_in_two_lists_is_told_apart(cx: &mut TestAppContext) {
    let vcx = open(cx, midgard(true, true));
    assert!(switch_in(vcx, "Crew", t("settingsRedesign.selfRoles.group.yours")).is_some());
    assert!(switch_in(vcx, "Crew", offer_group()).is_some());
}

/// Post with a part missing says which, in the Post row, until the person edits; with both it publishes, Post is off
/// and the row says so while it is on its way, then "published" fades as Saved does.
#[gpui::test]
fn post_says_what_is_missing_then_publishes(cx: &mut TestAppContext) {
    let (_view, vcx, calls) = open_recording(cx, with_panel());
    let post = t("settingsRedesign.selfRoles.post");
    assert_eq!(post_hint(vcx), None, "no progress before anything goes");
    assert!(!described(vcx, t("admin.bot.rolePanel.pending")));
    click_node(vcx, "Button", post);
    redraw(vcx);
    assert_eq!(
        post_hint(vcx).as_deref(),
        Some(t("settingsRedesign.selfRoles.missing.channel"))
    );
    click_node(vcx, "ComboBox", t("settingsRedesign.selfRoles.channel"));
    redraw(vcx);
    click_node(vcx, "ListBoxOption", "general");
    redraw(vcx);
    assert_eq!(post_hint(vcx), None, "an edit clears it");
    click_node(vcx, "Button", post);
    redraw(vcx);
    assert_eq!(
        post_hint(vcx).as_deref(),
        Some(t("settingsRedesign.selfRoles.missing.reaction"))
    );
    click_node(
        vcx,
        "TextInput",
        &tf("botCommand.rolepanel.emojiFor", &[("role", "Crew")]),
    );
    vcx.simulate_input("🎉");
    redraw(vcx);
    assert_eq!(post_hint(vcx), None, "typing clears it");
    assert!(calls.borrow().is_empty());
    click_node(vcx, "Button", post);
    redraw(vcx);
    assert_eq!(*calls.borrow(), vec!["publish 1".to_owned()]);
    let tree = tree_now(vcx);
    let button = tree
        .by_role("Button")
        .find(|n| n.name() == Some(t("admin.bot.rolePanel.publishing")))
        .expect("Post, publishing");
    assert!(button.disabled, "off while it is on its way");
    assert_eq!(
        post_hint(vcx).as_deref(),
        Some(t("admin.bot.rolePanel.pending"))
    );
    let w = window(vcx);
    assert!(vcx.update(|_, cx| {
        dilla_desktop::screens::members::self_roles::answer_publish_for_tests(w, true, cx)
    }));
    redraw(vcx);
    assert_eq!(
        post_hint(vcx).as_deref(),
        Some(t("admin.bot.rolePanel.published"))
    );
    vcx.executor()
        .advance_clock(dilla_desktop_ui::components::settings::states::SAVED_SHOWN);
    redraw(vcx);
    assert_eq!(post_hint(vcx), None, "published fades");
}

/// server-06-selfroles.png: "Leave empty to skip this role" is the hint of a reaction row whose field is empty (night
/// owl), "Reaction that gives this role" that of one with its reaction typed (artist); no line of it sits under the card.
#[gpui::test]
fn the_skip_hint_is_an_empty_reaction_rows_hint(cx: &mut TestAppContext) {
    let vcx = open(cx, with_panel());
    let skip = t("settingsRedesign.selfRoles.reactionHint");
    let reaction = t("settingsRedesign.selfRoles.reaction");
    // The descriptions of the nodes named Crew (its Your roles, offer and reaction rows),
    // and whether any node is named by the skip hint (a line of its own).
    let crew = |vcx: &mut VisualTestContext, skip: &str| {
        let _ = tree_now(vcx);
        vcx.update(|window, _| {
            let update = window.a11y_tree_update().expect("accessibility is on");
            let described: Vec<String> = update
                .nodes
                .iter()
                .filter(|(_, n)| n.label() == Some("Crew"))
                .filter_map(|(_, n)| n.description().map(str::to_owned))
                .collect();
            let own_line = update.nodes.iter().any(|(_, n)| n.label() == Some(skip));
            (described, own_line)
        })
    };
    let panel_row = |vcx: &mut VisualTestContext| {
        crew(vcx, skip)
            .0
            .into_iter()
            .find(|d| d == skip || d == reaction)
    };
    assert!(!crew(vcx, skip).1, "no line of its own under the card");
    assert_eq!(
        panel_row(vcx).as_deref(),
        Some(skip),
        "empty: the skip hint"
    );
    click_node(
        vcx,
        "TextInput",
        &tf("botCommand.rolepanel.emojiFor", &[("role", "Crew")]),
    );
    vcx.simulate_input("🎉");
    redraw(vcx);
    assert_eq!(
        panel_row(vcx).as_deref(),
        Some(reaction),
        "typed: what it is"
    );
}

/// server-06-selfroles.png: a role's colour dot is before its name, on the label's line, in every list and in the role
/// panel; nothing sits between the text and the switch.
#[gpui::test]
fn the_role_dot_is_before_the_name(cx: &mut TestAppContext) {
    let vcx = open(cx, with_panel());
    for row in [
        format!("self-mine-{}", hex(&CREW)),
        format!("self-offer-{}", hex(&CREW)),
        format!("panel-emoji-{}", hex(&CREW)),
    ] {
        let at = |vcx: &mut VisualTestContext, s: String| {
            let s: &'static str = Box::leak(s.into_boxed_str());
            vcx.debug_bounds(s)
                .unwrap_or_else(|| panic!("{s} is drawn"))
        };
        let dot = at(vcx, format!("settings-row-{row}-dot"));
        let text = at(vcx, format!("settings-row-{row}-text"));
        let label = at(vcx, format!("settings-row-{row}-label"));
        assert!(
            (f32::from(dot.origin.x) - f32::from(text.origin.x)).abs() < 0.5,
            "{row}: the dot starts the text: {dot:?} {text:?}"
        );
        assert!(
            f32::from(dot.origin.x + dot.size.width) + 7.5 < f32::from(label.origin.x) + 0.5,
            "{row}: 8 before the name: {dot:?} {label:?}"
        );
        assert!(
            (f32::from(dot.size.width) - 9.0).abs() < 0.5,
            "{row}: 9 wide"
        );
    }
}

/// Design server-06: the switches of Your roles and Roles members can give themselves end on the same edge as the
/// reaction field (the switch's 4px target padding hangs outside the row, as every settings switch's does).
#[gpui::test]
fn the_switches_end_on_the_reaction_fields_edge(cx: &mut TestAppContext) {
    let vcx = open(cx, with_panel());
    let field = vcx
        .debug_bounds(Box::leak(
            format!("settings-row-panel-emoji-{}-control", hex(&CREW)).into_boxed_str(),
        ))
        .expect("the reaction row's control");
    let edge = f32::from(field.origin.x + field.size.width);
    let tree = tree_now(vcx);
    let switches: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| n.role == "Switch" && n.label.as_deref() == Some("Crew"))
        .collect();
    assert_eq!(switches.len(), 2, "Crew in both lists");
    for s in switches {
        let [x, _, w, _] = s.bounds.expect("bounds");
        let track_right = (x + w) as f32 - 4.0;
        assert!(
            (track_right - edge).abs() < 0.5,
            "the track ends at {track_right}, the field at {edge}"
        );
    }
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
