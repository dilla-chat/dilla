//! Task 20: Bot and Music (README §4). The Bot page's groups: `{bot}` (the status card, the health row second),
//! Capabilities (a section draft whose Save asks for a second factor, then sends the set), Voice, Channels (with the
//! Releases row that left Channels) and Webhooks. Disable confirms in the danger tone, then asks for the second factor;
//! the card's actions say how they went in its hint. Music: Who can DJ (role chips, edited in Roles), Playback and
//! Sources, its rows one section draft.

use std::cell::RefCell;
use std::rc::Rc;

use dilla_client::state::AppState;
use dilla_client::state::server_admin::{ReleasesAvailability, ReleasesSettings};
use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::bot_admin::bot_page::{self, StepUp};
use dilla_desktop::screens::settings_host::Dest;
use dilla_desktop::slots::SectionId;
use dilla_desktop::strings::{t, tf};
use gpui::{TestAppContext, VisualTestContext};
use zeroize::Zeroizing;

use crate::frame_app::{focused, lone_server_view, press, redraw};
use crate::support::{COMMUNITY, click_node, managed_state, says, tree_now};

type View = gpui::Entity<dilla_desktop::screens::server_settings::ServerSettingsView>;

/// The Bot's name as the page shows it (no member row: the fallback).
fn bot() -> &'static str {
    t("serverSettings.bot.fallbackName")
}

fn state() -> AppState {
    let mut s = managed_state(COMMUNITY);
    let general = s.channels[0].id;
    s.server_admin.releases.insert(
        COMMUNITY,
        ReleasesSettings {
            enabled: true,
            channel: Some(general),
            availability: ReleasesAvailability::Available,
        },
    );
    s
}

/// The section open over `state`, with every Bot and Music call written to the returned log and a second factor that
/// answers at once ("step-up" in the log).
fn open(
    cx: &mut TestAppContext,
    section: ServerSection,
    state: AppState,
) -> (View, &mut VisualTestContext, Rc<RefCell<Vec<String>>>) {
    let (view, vcx, _) = lone_server_view(cx, COMMUNITY, Some(section), state);
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(2400.0)));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let (log, asked) = (calls.clone(), calls.clone());
    vcx.update(|_, cx| {
        bot_page::record_calls_for_tests(log, cx);
        cx.set_global(StepUp(Rc::new(move |then, window, cx| {
            asked.borrow_mut().push("step-up".to_owned());
            then(Zeroizing::new("000000".to_owned()), window, cx);
        })));
    });
    redraw(vcx);
    (view, vcx, calls)
}

fn workspace(
    view: &View,
    vcx: &mut VisualTestContext,
) -> dilla_desktop::screens::settings_host::SettingsWorkspace {
    view.read_with(vcx, |v, _| v.workspace())
}

fn dirty(view: &View, vcx: &mut VisualTestContext) -> bool {
    workspace(view, vcx)
        .borrow()
        .flags()
        .is_some_and(|f| f.dirty)
}

/// The description (hint) of the row whose label is `label`.
fn description_of(vcx: &mut VisualTestContext, label: &str) -> Option<String> {
    let _ = tree_now(vcx);
    vcx.update(|window, _| {
        window
            .a11y_tree_update()
            .expect("accessibility is on")
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label) && n.description().is_some())
            .and_then(|(_, n)| n.description().map(str::to_owned))
    })
}

fn heading_y(vcx: &mut VisualTestContext, key: &str) -> f64 {
    tree_now(vcx)
        .find("Heading", t(key))
        .and_then(|n| n.bounds)
        .map(|b| b[1])
        .unwrap_or_else(|| panic!("{key}"))
}

fn tab_walk(vcx: &mut VisualTestContext) -> Vec<String> {
    let mut walk = Vec::new();
    for _ in 0..80 {
        press(vcx, "tab");
        if let Some((_, n)) = focused(vcx) {
            walk.push(n);
        }
    }
    walk
}

// ---- Bot ----

/// Review focus 1: a capability toggled is a draft (the bar shows, nothing is sent); leaving asks first; Save asks for
/// the second factor, then sends one set.
#[gpui::test]
fn bot_capabilities_draft_asks_for_step_up_on_save(cx: &mut TestAppContext) {
    let (view, vcx, calls) = open(cx, ServerSection::Bot, state());
    assert!(says(&tree_now(vcx), t("settingsRedesign.bot.capsNote")));
    click_node(vcx, "Switch", t("serverSettings.bot.cap.polls"));
    redraw(vcx);
    assert!(dirty(&view, vcx), "a draft");
    assert!(calls.borrow().is_empty(), "nothing sent");
    let ws = workspace(&view, vcx);
    let held = ws
        .borrow_mut()
        .request(Dest::Section(SectionId::Server(ServerSection::Members)));
    assert!(
        matches!(held, dilla_desktop::edit_state::Nav::Prompt),
        "leaving asks first"
    );
    ws.borrow_mut().keep_editing();
    ws.borrow_mut().save();
    redraw(vcx);
    redraw(vcx);
    let mask = (1u64 << 1) | (1 << 8);
    assert_eq!(
        *calls.borrow(),
        vec!["step-up".to_owned(), format!("configure {mask}")],
        "the second factor, then one set"
    );
    assert!(!dirty(&view, vcx), "saved");
}

/// Disable (the card's menu) confirms in the danger tone, then disables. No second factor is asked: the instance's
/// disable takes none (coordinator ruling; server-side step-up for it is a follow-up).
#[gpui::test]
fn bot_disable_confirms_then_sends(cx: &mut TestAppContext) {
    let (_view, vcx, calls) = open(cx, ServerSection::Bot, state());
    click_node(
        vcx,
        "Button",
        &tf("serverSettings.bot.moreActions", &[("bot", bot())]),
    );
    redraw(vcx);
    click_node(
        vcx,
        "MenuItem",
        &tf("serverSettings.bot.menu.disable", &[("bot", bot())]),
    );
    redraw(vcx);
    assert!(says(
        &tree_now(vcx),
        &tf("settingsRedesign.bot.disable.title", &[("bot", bot())])
    ));
    assert!(
        vcx.debug_bounds("confirm-tone-bot-disable-danger")
            .is_some(),
        "the danger tone"
    );
    assert!(calls.borrow().is_empty(), "nothing before the confirm");
    click_node(vcx, "Button", t("settingsRedesign.bot.disable.confirm"));
    redraw(vcx);
    assert_eq!(*calls.borrow(), vec!["disable".to_owned()], "no step-up");
    assert!(
        description_of(vcx, bot()).is_some_and(|d| d.contains(t("admin.bot.disabledNotice"))),
        "the card says so"
    );
}

/// Restart says how it went in the card's hint: "restarted" once the Bot's acknowledged count caught up.
#[gpui::test]
fn bot_actions_report_in_card_hint(cx: &mut TestAppContext) {
    let (_view, vcx, calls) = open(cx, ServerSection::Bot, state());
    click_node(vcx, "Button", t("serverSettings.bot.restart"));
    redraw(vcx);
    assert_eq!(*calls.borrow(), vec!["restart".to_owned()]);
    let restarted = tf("serverSettings.bot.restarted", &[("bot", bot())]);
    assert!(
        description_of(vcx, bot()).is_some_and(|d| d.contains(&restarted)),
        "the card says so"
    );
    // The card is the first group, the health row its second row.
    let tree = tree_now(vcx);
    let y = |label: &str| {
        tree.nodes
            .iter()
            .find(|n| n.name() == Some(label))
            .and_then(|n| n.bounds)
            .map(|b| b[1])
    };
    assert!(y(bot()).is_some());
    assert!(heading_y(vcx, "settingsRedesign.bot.group.caps") > y(bot()).expect("the card"));
}

/// A restart the Bot has not acknowledged yet says it is pending.
#[gpui::test]
fn a_restart_not_picked_up_yet_says_pending(cx: &mut TestAppContext) {
    let (_view, vcx, calls) = open(cx, ServerSection::Bot, state());
    vcx.update(|_, cx| bot_page::answer_restart_for_tests(Ok((3, 2)), cx));
    click_node(vcx, "Button", t("serverSettings.bot.restart"));
    redraw(vcx);
    assert_eq!(*calls.borrow(), vec!["restart".to_owned()]);
    let pending = tf("serverSettings.bot.restartPending", &[("bot", bot())]);
    assert!(
        description_of(vcx, bot()).is_some_and(|d| d.contains(&pending)),
        "pending"
    );
}

/// A failed restart says why in the card's hint.
#[gpui::test]
fn a_failed_restart_says_why_in_the_card(cx: &mut TestAppContext) {
    let (_view, vcx, _calls) = open(cx, ServerSection::Bot, state());
    vcx.update(|_, cx| bot_page::answer_restart_for_tests(Err("E_BUSY"), cx));
    click_node(vcx, "Button", t("serverSettings.bot.restart"));
    redraw(vcx);
    let why = bot_page::error_line(&dilla_client::ClientError::Sync("E_BUSY".to_owned()));
    assert!(
        description_of(vcx, bot()).is_some_and(|d| d.contains(&why)),
        "{why}"
    );
    assert!(
        !description_of(vcx, bot())
            .is_some_and(|d| d.contains(&tf("serverSettings.bot.restarted", &[("bot", bot())]))),
    );
}

// ---- Releases ----

/// The Releases row left Channels for the Bot page's Channels group: the switch and the channel's name show as they
/// were.
#[gpui::test]
fn releases_row_lives_in_bot_channels_and_keeps_its_value(cx: &mut TestAppContext) {
    let (_view, vcx, _calls) = open(cx, ServerSection::Bot, state());
    let tree = tree_now(vcx);
    let switch = tree
        .find("Switch", t("admin.releases.label"))
        .expect("the releases switch");
    let name = tree
        .find("TextInput", t("admin.releases.name"))
        .expect("the name field");
    assert_eq!(name.value.as_deref(), Some("general"));
    assert!(says(&tree, t("settingsRedesign.bot.channelsNote")));
    let channels = heading_y(vcx, "settingsRedesign.bot.group.channels");
    let webhooks = heading_y(vcx, "settingsRedesign.bot.group.webhooks");
    let at = switch.bounds.expect("bounds")[1];
    assert!(channels < at && at < webhooks, "inside Channels");
}

/// Turning releases off confirms first, in the accent tone (the channel stays).
#[gpui::test]
fn releases_off_confirms_accent(cx: &mut TestAppContext) {
    let (_view, vcx, _calls) = open(cx, ServerSection::Bot, state());
    click_node(vcx, "Switch", t("admin.releases.label"));
    redraw(vcx);
    assert!(says(&tree_now(vcx), t("admin.releases.off.title")));
    assert!(
        vcx.debug_bounds("confirm-tone-releases-off-dialog-accent")
            .is_some()
    );
}

// ---- Music ----

/// Volume and idle are one draft: two changes, one Save, one call; no "Music settings saved." line.
#[gpui::test]
fn music_rows_share_one_draft(cx: &mut TestAppContext) {
    let (view, vcx, calls) = open(cx, ServerSection::Music, state());
    for key in [
        "settingsRedesign.music.group.dj",
        "settingsRedesign.music.group.playback",
        "settingsRedesign.music.group.sources",
    ] {
        assert!(tree_now(vcx).has("Heading", t(key)), "{key}");
    }
    click_node(vcx, "RadioButton", t("settingsRedesign.music.volume.75"));
    redraw(vcx);
    click_node(vcx, "RadioButton", t("settingsRedesign.music.idle.30"));
    redraw(vcx);
    assert!(calls.borrow().is_empty(), "nothing sent");
    assert!(dirty(&view, vcx));
    workspace(&view, vcx).borrow_mut().save();
    redraw(vcx);
    redraw(vcx);
    assert_eq!(*calls.borrow(), vec!["music 75 30".to_owned()]);
    assert!(!says(&tree_now(vcx), t("serverSettings.music.saved")));
    // The idle hint names no minutes of its own.
    let hint = tf("settingsRedesign.music.idleHint", &[("bot", bot())]);
    assert!(!hint.contains("30"));
}

/// The roles with Control music show as chips; Edit in Roles goes through the settings guard (a draft asks first).
#[gpui::test]
fn dj_roles_show_as_chips_and_edit_in_roles_goes_through_guard(cx: &mut TestAppContext) {
    use dilla_client::state::roles::RoleSummary;
    let mut s = state();
    s.roles.roles.insert(
        COMMUNITY,
        vec![
            RoleSummary {
                id: [0; 16],
                name: "@everyone".into(),
                color: 0,
                position: 0,
                hoist: false,
                mentionable: false,
                allow: 0,
                deny: 0,
                members: 0,
            },
            RoleSummary {
                id: [31; 16],
                name: "Djs".into(),
                color: 0,
                position: 1,
                hoist: false,
                mentionable: false,
                allow: dilla_client::features::roles::perm::CONTROL_MUSIC,
                deny: 0,
                members: 0,
            },
        ],
    );
    let (view, vcx, _calls) = open(cx, ServerSection::Music, s);
    assert!(says(&tree_now(vcx), t("settingsRedesign.music.djLabel")));
    assert!(
        vcx.debug_bounds("music-dj-chip-Djs").is_some(),
        "Djs is a chip"
    );
    click_node(vcx, "RadioButton", t("settingsRedesign.music.volume.75"));
    redraw(vcx);
    click_node(vcx, "Button", t("settingsRedesign.bot.editInRoles"));
    redraw(vcx);
    let ws = workspace(&view, vcx);
    assert!(ws.borrow().prompt().is_some(), "the draft asks first");
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Music)
    );
    click_node(vcx, "Button", "Discard changes");
    redraw(vcx);
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Roles)
    );
}

#[gpui::test]
fn bot_music_a11y_lint_clean(cx: &mut TestAppContext) {
    let (_view, vcx, _calls) = open(cx, ServerSection::Bot, state());
    assert_eq!(tree_now(vcx).lint(), Vec::new());
    let walk = tab_walk(vcx);
    let at = |name: &str| {
        walk.iter()
            .position(|n| n == name)
            .unwrap_or_else(|| panic!("{name} in {walk:?}"))
    };
    let restart = at(t("serverSettings.bot.restart"));
    let polls = at(t("serverSettings.bot.cap.polls"));
    let roles = at(t("settingsRedesign.bot.editInRoles"));
    let releases = at(t("admin.releases.label"));
    let create = at(t("bot.webhooks.create"));
    assert!(
        restart < polls && polls < roles && roles < releases && releases < create,
        "{walk:?}"
    );
    let (_view, vcx, _calls) = open(cx, ServerSection::Music, state());
    assert_eq!(tree_now(vcx).lint(), Vec::new());
    let walk = tab_walk(vcx);
    assert!(
        walk.iter()
            .any(|n| n == t("settingsRedesign.bot.editInRoles"))
    );
    // A segmented choice is one Tab stop, on its checked option (50%); the arrows move inside it, to 75%.
    assert!(
        walk.iter()
            .any(|n| n == t("settingsRedesign.music.volume.50"))
    );
    for _ in 0..80 {
        if focused(vcx).is_some_and(|(_, n)| n == t("settingsRedesign.music.volume.50")) {
            break;
        }
        press(vcx, "tab");
    }
    press(vcx, "right");
    assert_eq!(
        focused(vcx).map(|(_, n)| n),
        Some(t("settingsRedesign.music.volume.75").to_owned()),
        "the keyboard reaches 75%"
    );
}
