//! Task 15's parity, behaviour and keyboard tests for the server settings area (standard procedure S4-S6).
//!
//! - `parity_server_settings_<state>[_b]`: the area's 16 fixtures (`parity/fixtures/server-settings/`) against the web
//!   client's references, under the unchanged `tolerance.toml` (`dilla_parity::screen::assert_screen`). Linux only: the
//!   references are shot there.
//! - the behaviour tests of the e2e specs the brief names, which need a real dillad (`#[ignore]`d, `--include-ignored`).
//!   They drive the client's server-admin commands against it with the assertions the e2e specs make; the window side of
//!   each is the parity fixtures' steps (the settings screen is drawn from a fixture, not from a live client, until the
//!   shell's route host (Task 8) opens it).
//! - `keyboard_*`: the settings' keyboard contract, on the pieces this area owns.

mod support;

use std::path::{Path, PathBuf};

use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::server_settings::model;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/server-settings")
        .join(format!("{name}.json"))
}

fn parity(name: &str) {
    if let Err(failure) = dilla_parity::screen::assert_screen(&fixture(name)) {
        panic!("{name}: {failure}");
    }
}

macro_rules! parity_tests {
    ($($test:ident => $state:literal),* $(,)?) => {$(
        #[test]
        // Every fixture of this list: the redesign's frame (plan 2026-12-17 Task 3) moves the shots.
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            ignore = "references are Linux and macOS only"
        )]
        fn $test() {
            parity($state);
        }
    )*};
}

parity_tests! {
    parity_server_settings_overview => "overview",
    parity_server_settings_overview_b => "overview-b",
    parity_server_settings_afk => "afk",
    parity_server_settings_afk_b => "afk-b",
    parity_server_settings_invites => "invites",
    parity_server_settings_invites_b => "invites-b",
    parity_server_settings_gifs => "gifs",
    parity_server_settings_gifs_b => "gifs-b",
    parity_server_settings_channels => "channels",
}

parity_tests! {
    parity_server_settings_danger => "danger",
    parity_server_settings_danger_b => "danger-b",
    parity_server_settings_join_roles => "join-roles",
    parity_server_settings_join_roles_b => "join-roles-b",
}

/// New members' Join role with no Bot installation (a fixture is an instance with none): the control stays, off, and
/// there is nothing to save.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the headless renderer is Linux only here"
)]
fn the_join_role_without_a_bot_is_off_with_the_way_to_the_bot() {
    use dilla_desktop::strings::t;
    let mut driver = dilla_parity::Driver::launch_fixture(&fixture("join-roles"), None, &[]);
    driver.wait_idle();
    let tree = driver.a11y_tree();
    assert!(
        tree.find("ComboBox", t("settingsRedesign.newMembers.joinRole"))
            .is_some_and(|n| n.disabled),
        "the join role control is off"
    );
    assert!(
        tree.find("Button", t("settingsRedesign.bot.openBot"))
            .is_some(),
        "the way to the Bot"
    );
    assert!(driver.element("settings-save").is_none());
}

/// New members with no Bot (a fixture is an instance with none): the warn banner, why the page cannot be used (no Bot
/// channel), the controls off, and no Load step.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the headless renderer is Linux only here"
)]
fn the_welcome_page_without_a_bot_shows_why_with_its_controls_off() {
    use dilla_desktop::strings::t;
    let mut driver = dilla_parity::Driver::launch_fixture(&fixture("welcome"), None, &[]);
    driver.wait_idle();
    let tree = driver.a11y_tree();
    let has = |key: &str| {
        tree.nodes
            .iter()
            .any(|n| n.label.as_deref().is_some_and(|l| l.contains(t(key))))
    };
    // The banner's copy past the Bot's name (`{bot}`), whatever the fixture calls it.
    let not_ready = t("settingsRedesign.bot.notReady")
        .split("{bot}")
        .max_by_key(|part| part.len())
        .unwrap_or_default()
        .trim();
    assert!(
        tree.nodes.iter().any(|n| n.role == "Alert"
            && n.label
                .as_deref()
                .is_some_and(|l| l.contains(not_ready))),
        "the warn banner"
    );
    assert!(has("admin.bot.welcomeSettings.noChannels"));
    assert!(!has("admin.bot.welcomeSettings.readOnly"));
    assert!(
        tree.find("Button", t("admin.bot.welcomeSettings.load"))
            .is_none(),
        "no Load step"
    );
    assert!(
        tree.find("ComboBox", t("settingsRedesign.newMembers.channel"))
            .is_some_and(|n| n.disabled),
        "the channel select is off"
    );
}

/// New members reads on open (the settings redesign): the fixture's server has a ready Bot with the welcome capability
/// and `general` marked; a fixture has no Bot, so the read answers as one that never configured Welcome. The channel
/// select and the message field show at once, with no Load button and no "configured" line.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the headless renderer is Linux only here"
)]
fn the_loaded_welcome_page_offers_the_channel_the_template_and_reload() {
    use dilla_desktop::strings::t;
    let mut driver = dilla_parity::Driver::launch_fixture(&fixture("welcome-loaded"), None, &[]);
    driver.wait_idle();
    let tree = driver.a11y_tree();
    let has = |role: &str, key: &str| {
        tree.nodes
            .iter()
            .any(|n| n.role == role && n.label.as_deref() == Some(t(key)))
    };
    let notes = |key: &str| {
        tree.nodes
            .iter()
            .any(|n| n.label.as_deref().is_some_and(|l| l.contains(t(key))))
    };
    assert!(!notes("admin.bot.welcomeSettings.requiresCapability"));
    assert!(!notes("admin.bot.welcomeSettings.noChannels"));
    assert!(
        !has("Button", "admin.bot.welcomeSettings.load"),
        "no Load step"
    );
    assert!(
        has("ComboBox", "settingsRedesign.newMembers.channel"),
        "the channel select"
    );
    assert!(
        has("MultilineTextInput", "settingsRedesign.newMembers.message"),
        "the message field"
    );
    assert!(
        !notes("admin.bot.welcomeSettings.configured"),
        "nothing is configured yet"
    );
}

/// Pastes `text` into `input`, as the platform paste does (its Change event follows).
fn paste_into<T: gpui::Focusable + 'static>(
    cx: &mut gpui::VisualTestContext,
    input: &gpui::Entity<T>,
    text: &str,
) {
    use gpui::Focusable as _;
    cx.update(|window, cx| {
        let handle = input.focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned())));
    cx.simulate_keystrokes("secondary-v");
    cx.run_until_parked();
}

/// The server's owner with a ready Bot that holds the welcome capability and one Bot channel: the Overview's name field
/// and the Welcome form are enabled, so they take keys.
fn managed_state(community: dilla_client::state::CommunityId) -> dilla_client::state::AppState {
    use dilla_client::state::bot_admin::{BotCatalog, CatalogState, Installation};
    use dilla_client::state::{AppState, Channel, ChannelGroupState, ChannelId, Community, UserId};
    let general = ChannelId([7; 16]);
    let mut state = AppState {
        communities: vec![Community {
            id: community,
            name: "Midgard".to_owned(),
            owner: UserId([2; 16]),
            policy_version: 0,
        }],
        channels: vec![Channel {
            id: general,
            community_id: community,
            kind: 0,
            mode: 0,
            name: "general".to_owned(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::default(),
            private: false,
        }],
        ..AppState::default()
    };
    state.bot_admin.installation.insert(
        community,
        Installation {
            id: [4; 16],
            state: 3,
            revision: 1,
            user_id: None,
            capabilities: 1 << 1,
            updated_at: 0,
            restart_requested: 0,
            restart_handled: 0,
            version: None,
            music_volume: 50,
            music_idle_minutes: 15,
        },
    );
    state.bot_admin.catalog.insert(
        community,
        BotCatalog {
            state: CatalogState::Ready,
            since: None,
            fingerprint: None,
            bot_channels: Some(vec![general]),
        },
    );
    state.roles.access.insert(
        community,
        dilla_client::features::roles::rank::access_of(0, 0, true),
    );
    state
}

fn body_in(
    cx: &mut gpui::TestAppContext,
    section: ServerSection,
) -> (
    gpui::Entity<dilla_desktop::screens::server_settings::Body>,
    &mut gpui::VisualTestContext,
) {
    let community = dilla_client::state::CommunityId([1; 16]);
    body_with(cx, section, managed_state(community))
}

/// [`body_in`] over `state` (a managed server: `state` starts from [`managed_state`]).
fn body_with(
    cx: &mut gpui::TestAppContext,
    section: ServerSection,
    state: dilla_client::state::AppState,
) -> (
    gpui::Entity<dilla_desktop::screens::server_settings::Body>,
    &mut gpui::VisualTestContext,
) {
    cx.update(dilla_desktop::install);
    let community = dilla_client::state::CommunityId([1; 16]);
    let (body, cx) = cx.add_window_view(|window, cx| {
        dilla_desktop::screens::server_settings::Body::new(
            community,
            std::sync::Arc::new(state),
            None,
            dilla_desktop::screens::shell::Clock::Local,
            window,
            cx,
        )
    });
    body.update(cx, |b, _| b.show(section));
    cx.run_until_parked();
    (body, cx)
}

/// WelcomeSettingsPanel.tsx's textarea has `maxLength={2000}` (UTF-16 code units): a paste past it stops at 2000, and
/// the draft holds the cut value.
#[gpui::test]
fn the_welcome_template_stops_at_2000_utf16_units(cx: &mut gpui::TestAppContext) {
    let (body, cx) = body_in(cx, ServerSection::NewMembers);
    // The form shows once the page is loaded; the textarea is then in the window to take the focus.
    let (draft, field) = body.read_with(cx, |b, _| (b.welcome.clone(), b.welcome_template.clone()));
    draft.borrow_mut().loaded = true;
    body.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    paste_into(cx, &field, &"a".repeat(2100));
    let value = field.read_with(cx, |s, _| s.value().to_string());
    assert_eq!(
        value.encode_utf16().count(),
        2000,
        "the field stops at the limit"
    );
    assert_eq!(
        draft.borrow().template.encode_utf16().count(),
        2000,
        "and the draft with it"
    );
}

/// The server name field keeps its own limit (checked on Save, as the web's Overview does): a paste of the same length
/// is not cut while typing.
#[gpui::test]
fn the_server_name_field_is_not_capped_like_the_template(cx: &mut gpui::TestAppContext) {
    let (body, cx) = body_in(cx, ServerSection::Overview);
    let name = body.read_with(cx, |b, _| b.name.clone());
    paste_into(cx, &name, &"b".repeat(2100));
    let value = name.read_with(cx, |s, _| s.value().to_string());
    assert_eq!(
        value.encode_utf16().count(),
        7 + 2100,
        "the name (\"Midgard\" and the paste) is not cut while typing"
    );
}

/// A text channel's name is a slug as it is typed in the edit dialog; a name it already has stays as it was until edited.
#[gpui::test]
fn a_renamed_text_channel_is_slugged_as_it_is_typed(cx: &mut gpui::TestAppContext) {
    let (body, cx) = body_in(cx, ServerSection::Channels);
    let general = dilla_client::state::ChannelId([7; 16]);
    cx.update(|window, cx| {
        body.update(cx, |b, cx| b.open_edit(general, window, cx));
    });
    cx.run_until_parked();
    let field = body.read_with(cx, |b, _| b.edit_name.clone());
    assert_eq!(
        field.read_with(cx, |s, _| s.value().to_string()),
        "general",
        "the name it has is shown as it is"
    );
    cx.update(|window, cx| {
        field.update(cx, |s, cx| s.set_value("", window, cx));
    });
    paste_into(cx, &field, "Jimbo's Guns");
    assert_eq!(
        field.read_with(cx, |s, _| s.value().to_string()),
        "jimbos-guns",
        "typed into the field, the name takes the slug's form"
    );
}

/// The loaded form as the app draws it (a GPUI-only reference: Jonas's "design, not pixels", ruling R34; the web's frame
/// of this state needs a Bot whose clock agrees with the shooter's frozen one).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_server_settings_welcome_loaded() {
    dilla_parity::screen::assert_native_screen(
        &fixture("welcome-loaded"),
        "server-settings-welcome-loaded",
        // New members reads on open: no Load step to press.
        |app| {
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("welcome-loaded differs from its golden shot: {e}"));
}

/// Channels, the Midgard Crew of the long name (`channels-b`). A GPUI reference since desktop polish 1 (Jonas 2026-11-29):
/// the copy pass's sentence-case labels ("No category", "Edit channel", "Off") differ from the web frame's.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_server_settings_channels_b() {
    dilla_parity::screen::assert_native_screen(
        &fixture("channels-b"),
        "server-settings-channels-b",
        |app| {
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("server-settings/channels-b differs from its golden shot: {e}"));
}

/// Edit channel with its permissions panel, at both sizes. A GPUI reference since desktop polish 1 (Jonas 2026-11-29): the
/// dialog sits at 12 %, its body scrolls under a fixed head and its Cancel and Save footer stays in the window, which the
/// web's frame does not do.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_channel_permissions() {
    dilla_parity::screen::assert_native_screen(
        &fixture("channel-permissions"),
        "server-settings-channel-permissions",
        |app| {
            app.click("edit-dev");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| {
        panic!("server-settings/channel-permissions differs from its golden shot: {e}")
    });
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_channel_permissions_b() {
    dilla_parity::screen::assert_native_screen(
        &fixture("channel-permissions-b"),
        "server-settings-channel-permissions-b",
        |app| {
            app.click("edit-Lounge");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| {
        panic!("server-settings/channel-permissions-b differs from its golden shot: {e}")
    });
}

/// The access rows of a private channel, closed: @everyone and the one role it admits, each a right chevron and no `[ ]`.
/// (An open row, its down chevron and View channels = Deny, are the next test's.)
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_channel_permissions_private() {
    dilla_parity::screen::assert_native_screen(
        &fixture("channel-permissions-private"),
        "server-settings-channel-permissions-private",
        |app| {
            app.click("edit-dev");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| {
        panic!("server-settings/channel-permissions-private differs from its golden shot: {e}")
    });
}

/// Jonas 2026-12-05: the Custom permissions rows are disclosures: a chevron and `aria-expanded`, never the toggle's `[ ]`
/// or `[x]` (which read as "everyone has access"). Access picker (Task 8): the rows sit under the collapsed Advanced
/// permissions, and the grid has no View channels row (only the picker sets it); the other rows still work.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "the automation build is driven on Linux and macOS"
)]
fn the_view_row_is_gone_from_the_advanced_grid() {
    use dilla_desktop::strings::t;
    let mut app =
        dilla_parity::Driver::launch_fixture(&fixture("channel-permissions-private"), None, &[]);
    app.wait_idle();
    app.click("edit-dev");
    app.wait_idle();
    let rows = |app: &mut dilla_parity::Driver| {
        let mut rows: Vec<_> = app
            .elements()
            .into_iter()
            .filter(|e| e.id.starts_with("perm-entry-"))
            .collect();
        rows.sort_by(|a, b| a.y.total_cmp(&b.y));
        rows
    };
    assert!(
        rows(&mut app).is_empty(),
        "Advanced permissions start closed"
    );
    let tree = app.a11y_tree();
    let advanced = tree
        .find("Button", t("chperm.advanced"))
        .expect("the Advanced permissions disclosure");
    assert_eq!(advanced.expanded, Some(false));
    app.click("perm-advanced");
    app.wait_idle();
    let tree = app.a11y_tree();
    assert_eq!(
        tree.find("Button", t("chperm.advanced"))
            .and_then(|n| n.expanded),
        Some(true)
    );
    assert!(
        app.text_lines()
            .iter()
            .any(|l| l.text == t("chperm.custom")),
        "the list is Custom permissions"
    );
    assert!(
        !app.text_lines().iter().any(|l| l.text == t("chperm.who")),
        "no longer Who has settings here"
    );
    let marks = |app: &mut dilla_parity::Driver| {
        app.text_lines()
            .into_iter()
            .filter(|l| l.text == "[ ]" || l.text == "[x]")
            .count()
    };
    assert_eq!(marks(&mut app), 0, "no toggle mark on an access row");
    let everyone = t("chperm.everyone");
    let row = tree
        .find("Button", everyone)
        .expect("the @everyone row's button");
    assert_eq!(row.expanded, Some(false), "closed: a right chevron");
    assert!(row.toggled.is_none(), "a disclosure, not a toggle");
    let id = rows(&mut app)
        .first()
        .expect("the @everyone row")
        .id
        .clone();
    app.click(&id);
    app.wait_idle();
    assert_eq!(marks(&mut app), 0, "nor when open");
    let tree = app.a11y_tree();
    assert_eq!(
        tree.find("Button", everyone).and_then(|n| n.expanded),
        Some(true),
        "open: a down chevron"
    );
    // The grid opens right under the row: its first row, where View channels was, is on screen.
    let lines = app.text_lines();
    assert!(
        !lines.iter().any(|l| l.text == t("perm.view")),
        "no View channels row in the grid"
    );
    let choices = tree.by_role("RadioButton").count();
    assert!(
        choices >= 3 && choices.is_multiple_of(3),
        "the other rows keep their three choices ({choices})"
    );
}

/// The access picker (Task 8) replaces the private switch: the channel's Permissions show who can access it as chips, the
/// muted fixed chip first, Everyone with its count for a public channel, and Add.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "the automation build is driven on Linux and macOS"
)]
fn the_picker_replaces_the_private_switch() {
    use dilla_desktop::strings::{t, tf};
    let mut app =
        dilla_parity::Driver::launch_fixture(&fixture("channel-access-public"), None, &[]);
    app.wait_idle();
    app.click("edit-dev");
    app.wait_idle();
    let tree = app.a11y_tree();
    assert!(
        tree.find("Switch", t("chperm.private")).is_none(),
        "no private switch"
    );
    assert!(
        tree.find("List", &tf("chperm.access.title", &[("name", "dev")]))
            .is_some(),
        "the chips are a list named for the channel"
    );
    let fixed = tree
        .find("Button", t("chperm.access.fixedChip"))
        .expect("the fixed chip");
    assert!(!fixed.click, "the fixed chip has no action");
    assert!(
        tree.find("Button", "Everyone, 3 members, remove").is_some(),
        "Everyone with its count, removable"
    );
    assert!(
        tree.find("ComboBox", t("chperm.access.add")).is_some(),
        "Add is a combo box"
    );
}

/// The AFK channel accepts no overwrites: a fixed "Everyone, always" and no Add, no grid.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "the automation build is driven on Linux and macOS"
)]
fn the_afk_channel_shows_a_fixed_everyone_and_no_add() {
    use dilla_desktop::strings::t;
    let mut app =
        dilla_parity::Driver::launch_fixture(&fixture("channel-access-public"), None, &[]);
    app.wait_idle();
    app.click("edit-AFK");
    app.wait_idle();
    let tree = app.a11y_tree();
    assert!(
        tree.find("Button", t("chperm.access.afkChip")).is_some(),
        "Everyone, always"
    );
    assert!(tree.find("ComboBox", t("chperm.access.add")).is_none());
    assert!(tree.find("Button", t("chperm.advanced")).is_none());
}

/// What [`access_body`] opens: the view, its window, #dev, what it said aloud and the state it was drawn from.
#[cfg(feature = "automation")]
type AccessBody<'a> = (
    gpui::Entity<dilla_desktop::screens::server_settings::Body>,
    &'a mut gpui::VisualTestContext,
    dilla_client::state::ChannelId,
    std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    std::sync::Arc<dilla_client::state::AppState>,
);

/// #dev's edit view drawn from a fixture (no client: nothing is ever written), with the access its fixture reads.
#[cfg(feature = "automation")]
fn access_body<'a>(cx: &'a mut gpui::TestAppContext, path: &Path) -> AccessBody<'a> {
    use dilla_desktop::screens::server_settings::{Body, BodyEvent};
    cx.update(dilla_desktop::install);
    let loaded = dilla_desktop::fixture::Fixture::load(path, None).expect("the fixture");
    let community = loaded.state.communities[0].id;
    let dev = loaded
        .state
        .channel_named(community, "dev")
        .expect("#dev")
        .id;
    let state = std::sync::Arc::new(loaded.state);
    let held = state.clone();
    let (body, vcx) = cx.add_window_view(|window, cx| {
        Body::new(
            community,
            held,
            None,
            dilla_desktop::screens::shell::Clock::Local,
            window,
            cx,
        )
    });
    let said = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let said = said.clone();
        vcx.update(|_, cx| {
            cx.subscribe(&body, move |_, e: &BodyEvent, _| {
                if let BodyEvent::Announce(m) = e {
                    said.borrow_mut().push(m.clone());
                }
            })
            .detach();
        });
    }
    body.update(vcx, |b, _| b.show(ServerSection::Channels));
    vcx.update(|window, cx| body.update(cx, |b, cx| b.open_edit(dev, window, cx)));
    vcx.run_until_parked();
    (body, vcx, dev, said, state)
}

/// The id key of the role named `name`.
#[cfg(feature = "automation")]
fn role_key(state: &dilla_client::state::AppState, name: &str) -> ([u8; 16], String) {
    let community = state.communities[0].id;
    let id = state.server_admin.roles[&community]
        .iter()
        .find(|r| r.name == name)
        .expect("the role")
        .id;
    (
        id,
        format!("r{}", dilla_client::features::server_admin::hex_id(&id)),
    )
}

/// Removing the Everyone chip asks the make-private confirm (the switch's dialog stays); confirming it edits the draft.
#[cfg(feature = "automation")]
#[gpui::test]
fn removing_everyone_asks_the_make_private_confirm(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::channel_access::ChipTarget;
    let (body, vcx, dev, said, _) = access_body(cx, &fixture("channel-access-public"));
    vcx.update(|window, cx| body.update(cx, |b, cx| b.access_remove(dev, "everyone", window, cx)));
    assert_eq!(
        body.read_with(vcx, |b, _| b.asking_private()),
        Some((dev, true))
    );
    assert!(
        body.read_with(vcx, |b, _| b.access_draft().is_none()),
        "nothing changes before the confirm"
    );
    vcx.update(|window, cx| body.update(cx, |b, cx| b.confirm_private(window, cx)));
    let draft = body
        .read_with(vcx, |b, _| b.access_draft())
        .expect("a draft");
    assert!(draft.private);
    assert!(!draft.access.contains(&ChipTarget::Everyone));
    assert_eq!(body.read_with(vcx, |b, _| b.asking_private()), None);
    assert_eq!(
        said.borrow().last().map(String::as_str),
        Some("Everyone can no longer see #dev")
    );
}

/// Adding Everyone back to a private channel asks the make-public confirm; confirming puts Everyone first in the draft.
#[cfg(feature = "automation")]
#[gpui::test]
fn adding_everyone_back_asks_the_make_public_confirm(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::channel_access::ChipTarget;
    let (body, vcx, dev, said, _) = access_body(cx, &fixture("channel-access-private"));
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| b.access_add(dev, "everyone", false, window, cx))
    });
    assert_eq!(
        body.read_with(vcx, |b, _| b.asking_private()),
        Some((dev, false))
    );
    vcx.update(|window, cx| body.update(cx, |b, cx| b.confirm_private(window, cx)));
    let draft = body
        .read_with(vcx, |b, _| b.access_draft())
        .expect("a draft");
    assert!(!draft.private);
    assert_eq!(draft.access.first(), Some(&ChipTarget::Everyone));
    assert_eq!(
        said.borrow().last().map(String::as_str),
        Some("Everyone can now see #dev")
    );
}

/// A chip's add or remove is a draft until Save: the channel's overwrites stay as read, and each change is said aloud.
#[cfg(feature = "automation")]
#[gpui::test]
fn chip_changes_are_a_draft_until_save(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::channel_access::ChipTarget;
    let (body, vcx, dev, said, state) = access_body(cx, &fixture("channel-access-private"));
    let community = state.communities[0].id;
    let (crew, crew_key) = role_key(&state, "crew");
    let mira = state.members[&community]
        .iter()
        .find(|m| m.display == "Mira")
        .expect("Mira")
        .user_id;
    let mira_key = format!("m{}", dilla_client::features::server_admin::hex_id(&mira.0));
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| {
            b.access_remove(dev, &crew_key, window, cx);
            b.access_add(dev, &mira_key, false, window, cx);
        })
    });
    let draft = body
        .read_with(vcx, |b, _| b.access_draft())
        .expect("the draft waits for Save");
    assert!(draft.private);
    assert!(!draft.access.contains(&ChipTarget::Role(crew)));
    assert!(draft.access.contains(&ChipTarget::Member(mira)));
    let saved = body
        .read_with(vcx, |b, _| b.access_saved(dev))
        .expect("the channel's access as read");
    assert!(
        saved.access.contains(&ChipTarget::Role(crew))
            && !saved.access.contains(&ChipTarget::Member(mira)),
        "the channel's overwrites stay as read"
    );
    assert_eq!(
        *said.borrow(),
        vec![
            "crew can no longer see #dev".to_owned(),
            "Mira can now see #dev".to_owned()
        ]
    );
}

/// A manager who is neither the owner nor an administrator: a draft that would hide #dev from them says so before Save,
/// and Save is held.
#[cfg(feature = "automation")]
#[gpui::test]
fn the_would_hide_warning_shows_before_save(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::channel_access::{ChipTarget, Held};
    let mut spec: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("channel-access-public")).unwrap())
            .unwrap();
    spec["viewer"] = "mira".into();
    spec["world"]["servers"][0]["roles"] = serde_json::json!([
        {"id": "crew", "name": "crew", "colour": "#5aa8e6", "permissions": ["view"], "members": ["bjorn"]},
        {"id": "mods", "name": "mods", "colour": "#ffd16a",
         "permissions": ["view", "manage_channels", "manage_roles"], "members": ["mira"]}
    ]);
    let dir = tempfile_dir("would-hide");
    let path = dir.join("would-hide.json");
    std::fs::write(&path, serde_json::to_string(&spec).unwrap()).unwrap();
    let (body, vcx, dev, _, state) = access_body(cx, &path);
    assert_eq!(body.read_with(vcx, |b, _| b.access_held(dev)), None);
    let (crew, crew_key) = role_key(&state, "crew");
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| {
            b.access_remove(dev, "everyone", window, cx);
            b.confirm_private(window, cx);
            b.access_add(dev, &crew_key, false, window, cx);
        })
    });
    let draft = body.read_with(vcx, |b, _| b.access_draft()).unwrap();
    assert!(draft.private && draft.access == [ChipTarget::Role(crew)]);
    assert_eq!(
        body.read_with(vcx, |b, _| b.access_held(dev)),
        Some(Held::WouldHide),
        "saving would hide #dev from mods"
    );
}

/// Draws a frame of the test window, so its debug bounds are those of the view as it stands.
#[cfg(feature = "automation")]
fn draw_frame(vcx: &mut gpui::VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

/// A public channel with no exceptions has no Except row: a quiet "Add exception" sits under the access row instead.
#[cfg(feature = "automation")]
#[gpui::test]
fn a_public_channel_without_exceptions_shows_add_exception_not_the_row(
    cx: &mut gpui::TestAppContext,
) {
    let (_body, vcx, _, _, _) = access_body(cx, &fixture("channel-access-public"));
    draw_frame(vcx);
    assert!(
        vcx.debug_bounds("access-add-exception").is_some(),
        "Add exception"
    );
    assert!(
        vcx.debug_bounds("access-except-row").is_none(),
        "no Except row"
    );
    assert!(
        vcx.debug_bounds("access-add-except").is_none(),
        "no second Add"
    );
    assert!(
        vcx.debug_bounds("access-add-access").is_some(),
        "the grant Add"
    );
}

/// Spec: the Except row takes roles and people in private channels too. A private channel without exceptions offers "Add
/// exception" as a public one does ("crew, except muted").
#[cfg(feature = "automation")]
#[gpui::test]
fn a_private_channel_without_exceptions_offers_add_exception(cx: &mut gpui::TestAppContext) {
    let (_body, vcx, _, _, _) = access_body(cx, &fixture("channel-access-private"));
    draw_frame(vcx);
    assert!(
        vcx.debug_bounds("access-add-exception").is_some(),
        "Add exception"
    );
    assert!(vcx.debug_bounds("access-except-row").is_none());
}

/// A channel that has exceptions shows the Except row, and no "Add exception" beside it.
#[cfg(feature = "automation")]
#[gpui::test]
fn a_channel_with_exceptions_shows_the_except_row(cx: &mut gpui::TestAppContext) {
    let (_body, vcx, _, _, _) = access_body(cx, &fixture("channel-access-exceptions"));
    draw_frame(vcx);
    assert!(vcx.debug_bounds("access-except-row").is_some());
    assert!(vcx.debug_bounds("access-add-except").is_some());
    assert!(vcx.debug_bounds("access-add-exception").is_none());
}

/// Activating "Add exception" opens the Except row with its Add focused: Enter opens the search and Enter picks the
/// first role, which lands in the draft as an exception.
#[cfg(feature = "automation")]
#[gpui::test]
fn add_exception_opens_the_except_row_with_add_focused(cx: &mut gpui::TestAppContext) {
    let (body, vcx, _, _, _) = access_body(cx, &fixture("channel-access-public"));
    draw_frame(vcx);
    let opener = vcx
        .debug_bounds("access-add-exception")
        .expect("Add exception");
    vcx.simulate_click(opener.center(), gpui::Modifiers::none());
    draw_frame(vcx);
    assert!(
        vcx.debug_bounds("access-except-row").is_some(),
        "the row opens"
    );
    assert!(
        vcx.debug_bounds("access-add-exception").is_none(),
        "and replaces the opener"
    );
    vcx.simulate_keystrokes("enter");
    draw_frame(vcx);
    vcx.simulate_keystrokes("enter");
    let draft = body
        .read_with(vcx, |b, _| b.access_draft())
        .expect("the pick is a draft");
    assert_eq!(
        draft.except.len(),
        1,
        "an exception, picked from the focused Add"
    );
    assert!(!draft.private);
}

/// The picker's goldens (GPUI-only references): a public channel (Everyone and its count), a private one (a role and a
/// person), and a public one with an exception.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_server_settings_channel_access_public() {
    access_golden("channel-access-public");
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_server_settings_channel_access_private() {
    access_golden("channel-access-private");
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_server_settings_channel_access_exceptions() {
    access_golden("channel-access-exceptions");
}

fn access_golden(name: &str) {
    dilla_parity::screen::assert_native_screen(
        &fixture(name),
        &format!("server-settings-{name}"),
        |app| {
            app.click("edit-dev");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("server-settings/{name} differs from its golden shot: {e}"));
}

/// Wire 9, GPUI-only references of Server settings › Overview's icon row: `native/server-settings-overview-icon` (an icon set,
/// Change and Remove), `native/server-settings-overview-icon-error` (a save refused, "not allowed": the icon set, Remove shown
/// and the danger alert) and `native/user-settings-crop-dialog-server` (the crop dialog on a first icon: the rounded-square
/// mask).
fn picture_row_reply(app: &mut dilla_parity::Driver, command: &str) {
    let reply = app.request(command);
    assert_eq!(reply, "ok", "{command}: {reply}");
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_overview_icon() {
    dilla_parity::screen::assert_native_screen(
        &fixture("overview-icon"),
        "server-settings-overview-icon",
        |app| {
            app.wait_for("server-icon-remove", std::time::Duration::from_secs(60));
        },
    )
    .unwrap_or_else(|e| panic!("server-settings/overview-icon differs from its golden shot: {e}"));
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_overview_icon_error() {
    dilla_parity::screen::assert_native_screen(
        &fixture("overview-icon"),
        "server-settings-overview-icon-error",
        |app| {
            picture_row_reply(app, "picture-sim answer forbidden");
            picture_row_reply(app, "picture-sim source");
            app.click("server-icon-change");
            app.wait_for("crop-save", std::time::Duration::from_secs(30));
            app.wait_idle();
            // The simulated save answers at once: the dialog closes and the row's alert is drawn in the same frame.
            app.click("crop-save");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| {
        panic!("server-settings/overview-icon (error) differs from its golden shot: {e}")
    });
}

#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_user_settings_crop_dialog_server() {
    dilla_parity::screen::assert_native_screen_focused(
        &fixture("overview-no-icon"),
        "user-settings-crop-dialog-server",
        |app| {
            picture_row_reply(app, "picture-sim source");
            app.click("server-icon-change");
            app.wait_for("crop-save", std::time::Duration::from_secs(30));
            app.wait_idle();
            // From the window's root (the pointer at rest, nothing focused) Tab goes into the dialog: the view's ring.
            app.rest();
            app.press("tab");
            app.wait_idle();
            assert_eq!(app.focused().as_deref(), Some("crop-view"));
        },
    )
    .unwrap_or_else(|e| {
        panic!("server-settings/overview-no-icon (crop dialog) differs from its golden shot: {e}")
    });
}

/// A GPUI-only reference (`native/server-settings-bot-channel`, the docs' Bot channel switch): the owner edits #dev, one
/// of the Bot's channels, and its editor shows the Bot channel switch on.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_bot_channel() {
    dilla_parity::screen::assert_native_screen(
        &fixture("bot-channel"),
        "server-settings-bot-channel",
        |app| {
            // The fixture's step, which a native screen does not replay.
            app.click("edit-dev");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| panic!("server-settings/bot-channel differs from its golden shot: {e}"));
}

/// Part C wave 4 (Task 28), a GPUI-only reference (`native/server-settings-channel-history`): the owner edits #dev,
/// whose history for new members reads "Last 7 days"; the setting sits under Slow mode with its hint.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_channel_history() {
    dilla_parity::screen::assert_native_screen(
        &fixture("channel-history"),
        "server-settings-channel-history",
        |app| {
            // The fixture's step, which a native screen does not replay.
            app.click("edit-dev");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| {
        panic!("server-settings/channel-history differs from its golden shot: {e}")
    });
}

/// Part C wave 4 (Task 28): the history setting is a combo box named "History for new members" whose value is the
/// channel's depth, reached with the keyboard like the editor's other fields; a voice channel's editor has none.
#[test]
#[cfg(feature = "automation")]
fn the_history_setting_is_a_named_combo_box_with_its_value() {
    let mut app = dilla_parity::Driver::launch_fixture(&fixture("channel-history"), None, &[]);
    app.wait_idle();
    app.click("edit-dev");
    app.wait_idle();
    let tree = app.a11y_tree();
    let setting = tree
        .find("ComboBox", dilla_desktop::strings::t("history.setting"))
        .expect("the history setting");
    assert_eq!(
        setting.value.as_deref(),
        Some(dilla_desktop::strings::t("history.setting.7"))
    );
    assert_eq!(
        setting.description.as_deref(),
        Some(dilla_desktop::strings::t("history.setting.hint"))
    );
}

/// Desktop polish 1: Edit channel is the tallest editor (fields, the Bot channel switch, the permissions panel); in a 1280x800
/// window its body scrolls between the head and the footer, so Save stays inside the window, and the dialog sits at 12 %.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "the automation build is driven on Linux and macOS"
)]
fn a_tall_dialog_scrolls_its_body_and_keeps_its_footer() {
    let mut app = dilla_parity::Driver::launch_fixture(&fixture("bot-channel"), None, &[]);
    app.click("edit-dev");
    app.wait_for("edit-channel-save", std::time::Duration::from_secs(10));
    app.wait_idle();
    let save = app.element("edit-channel-save").expect("Save is drawn");
    assert!(
        save.y >= 0.0 && save.y + save.height <= 800.0,
        "Save spans {}..{} in an 800px window",
        save.y,
        save.y + save.height
    );
}

/// Jonas 2026-12-05: New category showed two Cancel buttons (the dialog's own and a footer copy) and its hint ran past the
/// dialog's right edge. One Cancel, and the hint wraps inside the panel.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "the automation build is driven on Linux and macOS"
)]
fn the_category_dialog_has_one_cancel_and_its_hint_wraps_inside_it() {
    let mut app = dilla_parity::Driver::launch_fixture(&fixture("bot-channel"), None, &[]);
    app.wait_for("new-category", std::time::Duration::from_secs(10));
    app.click("new-category");
    app.wait_idle();
    let tree = app.a11y_tree();
    let cancels = tree
        .by_role("Button")
        .filter(|n| n.name() == Some("Cancel"))
        .count();
    assert_eq!(cancels, 1, "one Cancel in the dialog");
    let dialog = tree
        .by_role("Dialog")
        .next()
        .and_then(|d| d.bounds)
        .expect("the dialog is drawn");
    // The painted line boxes of the hint (a node's own bounds are its layout box, which a long line does not widen).
    let hint_lines: Vec<_> = app
        .text_lines()
        .into_iter()
        .filter(|l| l.text.contains("characters (fewer") || l.text.contains("holds no messages"))
        .collect();
    assert!(
        hint_lines.len() >= 2,
        "the hint wraps onto lines: {:?}",
        hint_lines.iter().map(|l| &l.text).collect::<Vec<_>>()
    );
    for l in &hint_lines {
        let right = f64::from(l.bounds.x + l.bounds.width);
        assert!(
            right <= dialog[0] + dialog[2] + 0.5,
            "hint line {:?} ends at {right} past the dialog's edge {}",
            l.text,
            dialog[0] + dialog[2]
        );
    }
}

// ---- Edit channel's selects (Jonas 2026-12-07: "i cant click the dropdowns?") ----

/// channel-history (#dev at "Last 7 days", slow mode off) with one category, "Text", that #dev is not in: the Edit channel
/// dialog then shows all three selects.
#[cfg(feature = "automation")]
fn history_with_a_category() -> PathBuf {
    let mut spec: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("channel-history")).unwrap())
            .unwrap();
    spec["world"]["servers"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"id": "text", "kind": "category", "name": "Text", "position": 5}));
    let dir = tempfile_dir("edit-selects");
    let path = dir.join("edit-selects.json");
    std::fs::write(&path, serde_json::to_string(&spec).unwrap()).unwrap();
    path
}

/// The three selects of Edit channel, each with the option a test picks (a value other than the channel's own).
#[cfg(feature = "automation")]
fn edit_selects() -> [(&'static str, &'static str); 3] {
    use dilla_desktop::strings::t;
    [
        (t("admin.channel.category"), "Text"),
        (t("slow.label"), t("slow.s30")),
        (t("history.setting"), t("history.setting.30")),
    ]
}

/// The centre of an accessibility node's bounds, logical px.
#[cfg(feature = "automation")]
fn centre_of(node: &dilla_parity::a11y::Node) -> (f32, f32) {
    let [x, y, w, h] = node.bounds.expect("bounds");
    ((x + w / 2.0) as f32, (y + h / 2.0) as f32)
}

/// The open list of the select `name` and its option `label`.
#[cfg(feature = "automation")]
fn option_in<'a>(
    tree: &'a dilla_parity::a11y::Tree,
    name: &str,
    label: &str,
) -> &'a dilla_parity::a11y::Node {
    let list = tree
        .find("ListBox", name)
        .unwrap_or_else(|| panic!("{name}'s options are open"));
    list.children
        .iter()
        .filter_map(|id| tree.node(*id))
        .find(|n| n.name() == Some(label))
        .unwrap_or_else(|| panic!("{name} offers {label}"))
}

/// The share of device pixels inside `bounds` (logical px, the shot at scale 2) that differ between two shots.
#[cfg(feature = "automation")]
fn changed_share(before: &image::RgbaImage, after: &image::RgbaImage, bounds: [f64; 4]) -> f64 {
    let [x, y, w, h] = bounds.map(|v| (v * 2.0).round() as u32);
    let (mut changed, mut all) = (0u32, 0u32);
    for py in y..(y + h).min(after.height()) {
        for px in x..(x + w).min(after.width()) {
            all += 1;
            let (a, b) = (before.get_pixel(px, py).0, after.get_pixel(px, py).0);
            if a.iter().zip(b).any(|(p, q)| p.abs_diff(q) > 8) {
                changed += 1;
            }
        }
    }
    f64::from(changed) / f64::from(all.max(1))
}

/// The open list of `name` is drawn over the dialog: its box differs from the shot taken before it opened (a list drawn
/// under the dialog changes none of it; one on top changes its options' text and edges, its fill being close to the
/// dialog's).
#[cfg(feature = "automation")]
fn assert_list_drawn(
    app: &mut dilla_parity::Driver,
    before: &image::RgbaImage,
    tree: &dilla_parity::a11y::Tree,
    name: &str,
) {
    let list = tree
        .find("ListBox", name)
        .unwrap_or_else(|| panic!("{name}'s options are open"));
    let after = app.screenshot();
    let share = changed_share(before, &after, list.bounds.expect("the list's bounds"));
    assert!(
        share > 0.05,
        "{name}'s open list is drawn over the dialog (only {:.0} % of its box changed)",
        share * 100.0
    );
}

/// Each select of Edit channel opens on a click with its list drawn over the dialog, a click on another option picks it,
/// and the field shows it.
#[test]
#[cfg(feature = "automation")]
fn a_click_opens_each_edit_channel_select_and_picks_an_option() {
    let mut app = dilla_parity::Driver::launch_fixture(&history_with_a_category(), None, &[]);
    app.wait_idle();
    app.click("edit-dev");
    app.wait_idle();
    for (name, pick) in edit_selects() {
        let tree = app.a11y_tree();
        let field = tree
            .find("ComboBox", name)
            .unwrap_or_else(|| panic!("the {name} select"));
        assert_ne!(
            field.value.as_deref(),
            Some(pick),
            "{name} starts elsewhere"
        );
        let (x, y) = centre_of(field);
        let before = app.screenshot();
        app.click_at(x, y);
        app.wait_idle();
        let tree = app.a11y_tree();
        assert_eq!(
            tree.find("ComboBox", name).unwrap().expanded,
            Some(true),
            "a click opens {name}"
        );
        assert_list_drawn(&mut app, &before, &tree, name);
        let (x, y) = centre_of(option_in(&tree, name, pick));
        app.click_at(x, y);
        app.wait_idle();
        let tree = app.a11y_tree();
        let field = tree.find("ComboBox", name).unwrap();
        assert_eq!(field.value.as_deref(), Some(pick), "{name} shows the pick");
        assert_eq!(field.expanded, Some(false), "and closes");
        assert!(tree.find("ListBox", name).is_none());
    }
}

/// A select on a settings page (the GIFs rating, inside the settings frame's own layer) draws its open list over the page.
#[test]
#[cfg(feature = "automation")]
fn a_settings_page_select_draws_its_list_over_the_page() {
    let name = dilla_desktop::strings::t("settingsRedesign.emojiGifs.rating");
    let mut app = dilla_parity::Driver::launch_fixture(&fixture("gifs"), None, &[]);
    app.wait_idle();
    let tree = app.a11y_tree();
    let (x, y) = centre_of(tree.find("ComboBox", name).expect("the rating select"));
    let before = app.screenshot();
    app.click_at(x, y);
    app.wait_idle();
    let tree = app.a11y_tree();
    assert_list_drawn(&mut app, &before, &tree, name);
}

/// The same with the keyboard: Tab reaches each select, Enter opens it (drawn over the dialog), Down moves to the next
/// option and Enter picks it.
#[test]
#[cfg(feature = "automation")]
fn the_keyboard_opens_each_edit_channel_select_and_picks_an_option() {
    use dilla_desktop::strings::t;
    let mut app = dilla_parity::Driver::launch_fixture(&history_with_a_category(), None, &[]);
    app.wait_idle();
    app.click("edit-dev");
    app.wait_idle();
    // Down from the channel's own value: No category -> Text, Off -> 5 seconds, Last 7 days -> Last 30 days.
    let picks = [
        (t("admin.channel.category"), "Text"),
        (t("slow.label"), t("slow.s5")),
        (t("history.setting"), t("history.setting.30")),
    ];
    for (name, pick) in picks {
        let mut reached = false;
        for _ in 0..20 {
            app.press("tab");
            let tree = app.a11y_tree();
            if tree
                .focused()
                .is_some_and(|n| n.role == "ComboBox" && n.name() == Some(name))
            {
                reached = true;
                break;
            }
        }
        assert!(reached, "Tab reaches {name}");
        let before = app.screenshot();
        app.press("enter");
        app.wait_idle();
        let tree = app.a11y_tree();
        assert_eq!(
            tree.find("ComboBox", name).unwrap().expanded,
            Some(true),
            "Enter opens {name}"
        );
        assert_list_drawn(&mut app, &before, &tree, name);
        app.press("down");
        app.press("enter");
        app.wait_idle();
        let tree = app.a11y_tree();
        let field = tree.find("ComboBox", name).unwrap();
        assert_eq!(field.value.as_deref(), Some(pick), "{name} shows the pick");
        assert_eq!(field.expanded, Some(false), "and closes");
    }
}

/// Jonas's ruling: with no category in the server, Edit channel has no Category field (a select with nothing to choose);
/// with one, it shows.
#[test]
#[cfg(feature = "automation")]
fn the_category_field_shows_only_when_a_category_exists() {
    use dilla_desktop::strings::t;
    for (path, shown) in [
        (fixture("channel-history"), false),
        (history_with_a_category(), true),
    ] {
        let mut app = dilla_parity::Driver::launch_fixture(&path, None, &[]);
        app.wait_idle();
        app.click("edit-dev");
        app.wait_idle();
        let tree = app.a11y_tree();
        assert_eq!(
            tree.find("ComboBox", t("admin.channel.category")).is_some(),
            shown,
            "Category shown: {shown}"
        );
        assert!(
            tree.find("ComboBox", t("slow.label")).is_some()
                && tree.find("ComboBox", t("history.setting")).is_some(),
            "Slow mode and History always show"
        );
    }
}

/// The window's accessibility tree, in-process (its bounds in logical px).
#[cfg(feature = "automation")]
fn tree_now(vcx: &mut gpui::VisualTestContext) -> dilla_parity::a11y::Tree {
    use gpui::accesskit::Action;
    vcx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = f64::from(window.scale_factor());
        let update = window
            .a11y_tree_update()
            .expect("a frame with accessibility on");
        dilla_parity::a11y::Tree {
            root: update.tree.as_ref().map(|t| t.root.0),
            focus: update.focus.0,
            nodes: update
                .nodes
                .iter()
                .map(|(id, n)| dilla_parity::a11y::Node {
                    id: id.0,
                    role: format!("{:?}", n.role()),
                    label: n.label().map(str::to_owned),
                    value: n.value().map(str::to_owned),
                    description: None,
                    placeholder: None,
                    children: n.children().iter().map(|c| c.0).collect(),
                    bounds: n.bounds().map(|r| {
                        [
                            r.x0 / scale,
                            r.y0 / scale,
                            (r.x1 - r.x0) / scale,
                            (r.y1 - r.y0) / scale,
                        ]
                    }),
                    click: n.supports_action(Action::Click),
                    focus: n.supports_action(Action::Focus),
                    modal: n.is_modal(),
                    live: None,
                    toggled: None,
                    selected: n.is_selected(),
                    expanded: n.is_expanded(),
                    disabled: n.is_disabled(),
                })
                .collect(),
        }
    })
}

/// What Save sends follows the clicks: the category, the slow mode and the history depth picked in the dialog.
#[cfg(feature = "automation")]
#[gpui::test]
fn the_picked_options_are_what_save_sends(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::server_admin::Parent;
    use dilla_desktop::screens::server_settings::body::EditChoices;
    let (body, vcx, _, _, state) = access_body(cx, &history_with_a_category());
    let community = state.communities[0].id;
    let category = state
        .channel_named(community, "Text")
        .expect("the category")
        .id;
    assert_eq!(
        body.read_with(vcx, |b, _| b.edit_choices()),
        Some(EditChoices {
            parent: Parent::Keep,
            slowmode: None,
            history: None
        }),
        "nothing moved yet"
    );
    for (name, pick) in edit_selects() {
        let tree = tree_now(vcx);
        let (x, y) = centre_of(tree.find("ComboBox", name).expect("the select"));
        person_click(vcx, gpui::point(gpui::px(x), gpui::px(y)));
        let tree = tree_now(vcx);
        let (x, y) = centre_of(option_in(&tree, name, pick));
        person_click(vcx, gpui::point(gpui::px(x), gpui::px(y)));
    }
    assert_eq!(
        body.read_with(vcx, |b, _| b.edit_choices()),
        Some(EditChoices {
            parent: Parent::Category(category),
            slowmode: Some(30),
            history: Some(dilla_client::features::channel_access::HistoryChange { now: 7, to: 30 })
        })
    );
}

// ---- keyboard (S6) ----

/// The nav is one tab stop whose arrows move between the sections the permissions allow, in the registry's order.
#[test]
fn keyboard_server_settings_focus_order() {
    use dilla_client::state::server_admin::Access;
    let owner = dilla_client::features::server_admin::access_of(0, 0, true);
    let ids: Vec<&str> = model::nav_sections(&owner).iter().map(|s| s.id()).collect();
    assert_eq!(
        ids,
        [
            "overview",
            "roles",
            "invites",
            "bot",
            "music",
            "channels",
            // Plan 2026-12-17-settings-redesign Task 4: the merged sections, in the redesign's section order.
            "emoji",
            "members",
            "selfRoles",
            "newMembers",
            "bans",
            "moderationLog",
            "danger"
        ]
    );
    // A person who may do nothing special is offered only what every member may use, and the arrows have three stops.
    let member = Access {
        loaded: true,
        ..Access::default()
    };
    let ids: Vec<&str> = model::nav_sections(&member)
        .iter()
        .map(|s| s.id())
        .collect();
    assert_eq!(ids, ["members", "selfRoles", "danger"]);
}

/// Escape closes the settings (the frame's own handler, Task 6), and a section the person lost falls back to the first
/// they may use (ServerSettings.tsx).
#[test]
fn keyboard_server_settings_escape_and_lost_section() {
    let member = dilla_client::state::server_admin::Access {
        loaded: true,
        ..Default::default()
    };
    assert_eq!(
        model::active_of(Some(ServerSection::Overview), &member),
        Some(ServerSection::Members)
    );
}

/// Tab walks Leave server in its visual order and reaches the Leave button (`server-settings-leave`, registered by this
/// area on its own focus handle); Shift+Tab walks back out of it. The nav and the fields are the shared components'. The
/// settings redesign (plan Task 14) moved Leave out of the Overview into its own section, a member's (`danger-b`).
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the headless renderer is Linux only here"
)]
fn keyboard_server_settings_tab_reaches_leave_and_shift_tab_leaves_it() {
    let mut driver = dilla_parity::Driver::launch_fixture(&fixture("danger-b"), None, &[]);
    driver.wait_idle();
    let mut forward = Vec::new();
    for _ in 0..40 {
        driver.press("tab");
        driver.wait_idle();
        if let Some(id) = driver.focused() {
            forward.push(id.clone());
            if id == "server-settings-leave" {
                break;
            }
        }
    }
    assert_eq!(
        forward.last().map(String::as_str),
        Some("server-settings-leave"),
        "tabbing reaches the Leave button: {forward:?}"
    );
    driver.press("shift-tab");
    driver.wait_idle();
    assert_ne!(driver.focused().as_deref(), Some("server-settings-leave"));
}

/// Task 28 (T6c review m9): in a narrow settings body the GIF settings column shrinks to the row, as the web's
/// content-sized track does, instead of keeping the width its widest part would take: every part ends inside the
/// window.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the headless renderer is Linux only here"
)]
fn the_gif_settings_column_shrinks_in_a_narrow_body() {
    let mut json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("gifs")).unwrap()).unwrap();
    let width = 560.0;
    json["window"] = serde_json::json!([width as u32, 800]);
    let dir = tempfile_dir("t28-gifs-narrow");
    let narrow = dir.join("gifs-narrow.json");
    std::fs::write(&narrow, json.to_string()).unwrap();
    let mut driver = dilla_parity::Driver::launch_fixture(&narrow, None, &[]);
    driver.wait_idle();
    let column = driver
        .element("gif-settings")
        .expect("the GIF settings drew");
    assert!(
        column.x + column.width <= width,
        "the column ends at {} in a {width}px window",
        column.x + column.width
    );
    // Review L m8: the column's widest part (the key field, its 20rem basis) shrinks with it; a part that kept its width
    // would overflow the column, clipped, while the column itself ends inside the window.
    let field = driver.element("gif-key-field").expect("the key field drew");
    assert!(
        field.x + field.width <= column.x + column.width,
        "the key field ends at {} past the column's {}",
        field.x + field.width,
        column.x + column.width
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn tempfile_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Integration 3, step 2: the server menu's chevron, then its Server settings, opens Task 15's `ServerSettingsView` over the shell (THE server
/// settings host), one at a time, and Close brings the shell back.
#[cfg(feature = "automation")]
#[gpui::test]
fn the_server_menu_opens_the_server_settings_over_the_shell(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::app::{AppView, Launch};
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures/shell/channel-view.json");
    let loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect("the shell fixture");
    cx.update(dilla_desktop::install);
    let (app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.run_until_parked();
    assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), "shell");
    let open = vcx
        .debug_bounds("server-settings-open")
        .expect("the server menu's chevron");
    vcx.simulate_click(open.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    // M7: the chevron opens the server's menu; its first item opens the settings.
    let settings = vcx
        .debug_bounds("menu-item-settings")
        .expect("the server menu's Server settings");
    vcx.simulate_click(settings.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(
        app.read_with(vcx, |a, _| a.screen_name()),
        "server-settings"
    );
    let (view, over) = app.read_with(vcx, |a, _| a.server_settings()).unwrap();
    assert!(over, "over the shell, which comes back");
    // Review M8: the settings hold the keyboard (Tab and Escape reach them).
    let focus = view.read_with(vcx, gpui::Focusable::focus_handle);
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    assert!(
        vcx.update(|window, cx| focus.contains_focused(window, cx)),
        "the focus is in the settings"
    );
    view.update(vcx, |v, cx| v.request_close(cx));
    vcx.run_until_parked();
    assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), "shell");
    assert!(app.read_with(vcx, |a, _| a.server_settings()).is_none());
}

/// An edit waits with what was typed while the settings, the person's or the server's, are open over the shell.
#[cfg(feature = "automation")]
#[gpui::test]
fn an_edit_waits_while_the_settings_are_open(cx: &mut gpui::TestAppContext) {
    use dilla_client::state::TimelineItemState;
    use dilla_desktop::app::{AppView, Launch};
    use dilla_desktop::router::Route;
    use dilla_desktop::screens::messages::ui;
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures/shell/channel-view.json");
    let loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect("the shell fixture");
    cx.update(dilla_desktop::install);
    let (app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        let ui = ui::handle(window, cx).expect("the log");
        ui.update(cx, |u, cx| {
            let ctx = u.ctx.clone().expect("the log's context");
            let channel = ctx.channel.expect("an open channel");
            let own = ctx.state.timelines[&channel]
                .items
                .iter()
                .find(|i| i.state == TimelineItemState::Ok && i.mine(ctx.state.account.user_id));
            u.begin_edit(&ctx, own.expect("an own message"), window, cx);
            let input = u.editing.values().next().unwrap().input.clone();
            input.update(cx, |s, cx| s.set_value("typed", window, cx));
        });
    });
    let community = vcx.update(|window, cx| {
        let ui = ui::handle(window, cx).expect("the log");
        let ctx = ui.read(cx).ctx.clone().expect("the log's context");
        ctx.community.expect("a server")
    });
    for (route, screen) in [
        (Route::Settings(None), "settings"),
        (
            Route::ServerSettings {
                community,
                section: None,
            },
            "server-settings",
        ),
    ] {
        app.update_in(vcx, |a, window, cx| a.open_route(&route, window, cx));
        vcx.run_until_parked();
        assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), screen);
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), "shell");
        let texts = vcx.update(|window, cx| {
            let ui = ui::handle(window, cx).expect("the log");
            let open = ui.read(cx).editing.values();
            open.map(|e| e.input.read(cx).value().to_string())
                .collect::<Vec<_>>()
        });
        assert_eq!(texts, ["typed"], "after the {screen}");
        assert!(vcx.debug_bounds("message-editor").is_some());
    }
}

/// M7 (Shell.tsx `serverMenu`): the channel list head's ⌄ is the server's menu (ActionMenu, labelled `admin.open`; its
/// trigger is a tab stop, `tests/components.rs`): Server settings, Mute server and the four notify modes. Escape closes it
/// and leaves focus on the ⌄, from which Down opens it again; Enter on Mute server toggles it and keeps the menu open;
/// Enter on Server settings opens the server's settings.
#[cfg(feature = "automation")]
#[gpui::test]
fn the_server_menu_is_keyboard_reachable_and_lists_the_web_items(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::app::{AppView, Launch};
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures/shell/channel-view.json");
    let loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect("the shell fixture");
    cx.update(dilla_desktop::install);
    let (app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.run_until_parked();
    let items = [
        "menu-item-settings",
        "menu-item-mute",
        "menu-item-mode:default",
        "menu-item-mode:all",
        "menu-item-mode:mentions",
        "menu-item-mode:nothing",
    ];
    assert!(
        vcx.debug_bounds("menu-item-settings").is_none(),
        "closed at first"
    );
    let chevron = vcx
        .debug_bounds("server-settings-open")
        .expect("the server menu's chevron");
    vcx.simulate_click(chevron.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    for id in items {
        assert!(vcx.debug_bounds(id).is_some(), "{id} is in the menu");
    }
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("menu-item-settings").is_none(),
        "Escape closes it"
    );
    // Focus went back to the ⌄: Down opens the menu on its first item, Down again is Mute server; Enter toggles it and the
    // menu stays open.
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("menu-item-settings").is_some(),
        "Down opens it from the ⌄"
    );
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    activate(vcx);
    assert!(
        vcx.debug_bounds("menu-item-mute").is_some(),
        "the mute check keeps the menu open"
    );
    vcx.simulate_keystrokes("home");
    vcx.run_until_parked();
    activate(vcx);
    assert_eq!(
        app.read_with(vcx, |a, _| a.screen_name()),
        "server-settings"
    );
}

/// Mac report (2026-11-16): a person's click on the server menu's chevron opened nothing. A person's pointer arrives
/// first and rests (the hover style and the tooltip's timer run, the tooltip shows) before it presses; the test above
/// presses with no pointer move. A second click on the chevron closes the menu again.
#[cfg(feature = "automation")]
#[gpui::test]
fn a_persons_click_on_the_server_chevron_opens_and_closes_the_menu(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::app::{AppView, Launch};
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures/shell/channel-view.json");
    let loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect("the shell fixture");
    cx.update(dilla_desktop::install);
    let (_app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.run_until_parked();
    let chevron = vcx
        .debug_bounds("server-settings-open")
        .expect("the server menu's chevron")
        .center();
    person_click(vcx, chevron);
    assert!(
        vcx.debug_bounds("menu-item-settings").is_some(),
        "a click on the chevron opens the server menu"
    );
    person_click(vcx, chevron);
    assert!(
        vcx.debug_bounds("menu-item-settings").is_none(),
        "a second click closes it"
    );
}

/// The invite panel's "Expires after" and "Uses" choices take a person's click (Mac report, 2026-11-16: they kept 7 days
/// and 10).
#[cfg(feature = "automation")]
#[gpui::test]
fn a_click_chooses_the_invites_expiry_and_uses(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::app::{AppView, Launch};
    let loaded = dilla_desktop::fixture::Fixture::load(&fixture("invites"), None)
        .expect("the invites fixture");
    cx.update(dilla_desktop::install);
    let (_app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.run_until_parked();
    for (option, now, was) in [
        (
            "segmented-invite-ttl-3600",
            "segmented-invite-ttl-3600-checked",
            "segmented-invite-ttl-604800-checked",
        ),
        (
            "segmented-invite-uses-choice-1",
            "segmented-invite-uses-choice-1-checked",
            "segmented-invite-uses-choice-10-checked",
        ),
    ] {
        assert!(vcx.debug_bounds(was).is_some(), "{was} at first");
        let at = vcx
            .debug_bounds(option)
            .unwrap_or_else(|| panic!("{option} drew"))
            .center();
        person_click(vcx, at);
        assert!(vcx.debug_bounds(now).is_some(), "a click checks {option}");
        assert!(
            vcx.debug_bounds(was).is_none(),
            "{was} is no longer checked"
        );
    }
}

/// A person's click: the pointer moves there and rests past the tooltip delay, then presses and lets go.
#[cfg(feature = "automation")]
fn person_click(vcx: &mut gpui::VisualTestContext, at: gpui::Point<gpui::Pixels>) {
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    vcx.run_until_parked();
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// Enter as a person presses it: a click on the focused control fires on the key's release (gpui's keyboard click), which
/// `simulate_keystrokes` does not send.
#[cfg(feature = "automation")]
fn activate(vcx: &mut gpui::VisualTestContext) {
    vcx.simulate_keystrokes("enter");
    vcx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("a keystroke"),
    });
    vcx.run_until_parked();
}

/// Package 10b: a channel private from birth, made through the create dialog's flow against a real dillad.
mod live {
    use std::time::Duration;

    use dilla_client::features::channel_access::ChipTarget;
    use dilla_client::features::roles::perm;
    use dilla_client::features::signup::{NewChannelKind, PrivateAccess};
    use dilla_client::state::{CommunityId, UserId};
    use dilla_desktop::screens::create::flows::{
        PRIVATE_ROLES_MAX, offered_roles, private_access, role_rows, toggle_role,
    };

    use super::support::world;

    const WITHIN: Duration = Duration::from_secs(30);

    /// e2e/web/private.spec.ts (create): the owner makes a role for Ada, opens a new text channel with **private channel**
    /// on and the role ticked (Create.tsx: only roles under the creator's top, @everyone never), and creates it. Ada, who
    /// holds the role, sees the channel; Björn, who does not, never does, while a public channel made after it reaches
    /// him. The 98-role cap disables the rows past it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn create_private_channel_with_roles() {
        let tag = "p10b-private";
        let host = tokio::task::spawn_blocking(move || world::start_host(tag, "127.0.0.1:0", None))
            .await
            .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let olof = world::sign_up(&host, &invite, "olof", "Olof", tag).await;
        let ada = world::sign_up(&host, &invite, "ada", "Ada", tag).await;
        let bjorn = world::sign_up(&host, &invite, "bjorn", "Björn", tag).await;
        let (_host, olof, ada, bjorn, c) = tokio::task::spawn_blocking(move || {
            let c = world::community(&host, &olof, "crew", &[&ada, &bjorn]);
            for p in [&olof, &ada, &bjorn] {
                world::clear_session(p);
            }
            (host, olof, ada, bjorn, CommunityId(c))
        })
        .await
        .unwrap();
        let ada_id = UserId(ada.user_id);
        let (owner, ada, bjorn) = (
            world::start(&olof).await,
            world::start(&ada).await,
            world::start(&bjorn).await,
        );
        for client in [&owner, &ada, &bjorn] {
            world::wait_for(client, WITHIN, "the member list", |s| {
                s.members.get(&c).is_some_and(|m| m.len() == 3)
            })
            .await;
        }
        owner.roles().load_access(c).await.unwrap();
        let crew = owner
            .roles()
            .create_role(c, "crew-mates", 0x5A_A8E6, false, false, perm::VIEW_CHANNEL)
            .await
            .unwrap();
        owner.roles().grant_role(c, ada_id, crew).await.unwrap();
        owner.roles().load_access(c).await.unwrap();
        let s = world::wait_for(&owner, WITHIN, "the new role", |s| {
            s.roles.roles_of(c).iter().any(|r| r.id == crew)
        })
        .await;

        // What the dialog offers the owner: the role, never @everyone; a tick checks its row.
        let access = s.roles.access_of(c);
        assert!(access.manage_roles, "the owner gets the private switch");
        let offered = offered_roles(s.roles.roles_of(c), &access);
        assert_eq!(
            offered.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![crew],
            "every role below the owner's top but @everyone"
        );
        let mut ticked = Vec::new();
        let key: String = crew.iter().map(|b| format!("{b:02x}")).collect();
        toggle_role(&mut ticked, &offered, &key, true);
        toggle_role(&mut ticked, &offered, "not-a-role", true);
        assert_eq!(ticked, vec![crew]);
        let rows = role_rows(&offered, &ticked, PRIVATE_ROLES_MAX, Some("full"));
        assert!(rows[0].checked && !rows[0].disabled);
        // At the cap, an unticked row is disabled with its reason.
        let rows = role_rows(&offered, &[], 0, Some("full"));
        assert!(rows[0].disabled && rows[0].detail.as_deref() == Some("full"));

        let ticked = PrivateAccess {
            roles: ticked,
            members: Vec::new(),
        };
        let secret = owner
            .onboarding()
            .create_channel_with(c, NewChannelKind::Text, "secret", None, &[], Some(&ticked))
            .await
            .unwrap();
        // A private announcement channel is refused before anything is sent.
        assert!(
            owner
                .onboarding()
                .create_channel_with(
                    c,
                    NewChannelKind::Announcement,
                    "news",
                    None,
                    &[],
                    Some(&ticked)
                )
                .await
                .is_err()
        );
        owner
            .onboarding()
            .create_channel_with(c, NewChannelKind::Text, "lobby", None, &[], None)
            .await
            .unwrap();
        for client in [&owner, &ada, &bjorn] {
            client.refresh();
        }
        world::wait_for(&ada, WITHIN, "the private channel for its role", |s| {
            s.channel(secret).is_some()
        })
        .await;
        let s = world::wait_for(&bjorn, WITHIN, "the public channel", |s| {
            s.channel_named(c, "lobby").is_some()
        })
        .await;
        assert!(
            s.channel(secret).is_none() && s.channel_named(c, "secret").is_none(),
            "a member without the role never sees the private channel"
        );

        // Task 8: the dialog's picker names a person too. Its draft (Everyone removed, Björn added) is one create request
        // whose member allow lets Björn, and only him besides the owner, see the channel.
        let chosen = [ChipTarget::Member(UserId(
            bjorn.state().borrow().account.user_id.unwrap().0,
        ))];
        let access = private_access(true, &chosen).expect("a private create");
        assert_eq!(access.members.len(), 1);
        let theirs = owner
            .onboarding()
            .create_channel_with(
                c,
                NewChannelKind::Text,
                "for-bjorn",
                None,
                &[],
                Some(&access),
            )
            .await
            .unwrap();
        owner
            .onboarding()
            .create_channel_with(c, NewChannelKind::Text, "later", None, &[], None)
            .await
            .unwrap();
        for client in [&owner, &ada, &bjorn] {
            client.refresh();
        }
        world::wait_for(&bjorn, WITHIN, "the channel made for him", |s| {
            s.channel(theirs).is_some()
        })
        .await;
        let s = world::wait_for(&ada, WITHIN, "the public channel made after it", |s| {
            s.channel_named(c, "later").is_some()
        })
        .await;
        assert!(
            s.channel(theirs).is_none(),
            "a member the picker did not name never sees it"
        );
    }
}

/// Package 10d (ServerSettings.tsx's access effect): the person's access changes while server settings are open on Bans.
/// When ban members goes, the settings fall back to the first section still allowed, the unsaved draft goes, and
/// `workspace.permissionChanged` is said once (a later state with the same access says nothing again); a lost read of the
/// access says it too.
#[gpui::test]
fn permission_change_is_announced(cx: &mut gpui::TestAppContext) {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use dilla_client::state::roles::CommunityAccess;
    use dilla_client::state::{AppState, Community, CommunityId, UserId};
    use dilla_desktop::screens::server_settings::{
        AccessChange, ServerSettingsView, SettingsEvent, access_change,
    };
    use dilla_desktop::screens::shell::Clock;

    let community = CommunityId([4; 16]);
    let state_with = |access: CommunityAccess| {
        let mut s = AppState::default();
        s.communities.push(Community {
            id: community,
            name: "Crew".into(),
            owner: UserId([1; 16]),
            policy_version: 1,
        });
        s.roles.access.insert(community, access);
        Arc::new(s)
    };
    let moderator = CommunityAccess {
        loaded: true,
        ban_members: true,
        create_invite: true,
        ..CommunityAccess::default()
    };
    let demoted = CommunityAccess {
        ban_members: false,
        ..moderator.clone()
    };

    // The rule alone.
    let access = |a: &CommunityAccess| dilla_client::state::server_admin::Access::from(a);
    assert_eq!(
        access_change(
            Some(ServerSection::Bans),
            Some(ServerSection::Bans),
            None,
            &access(&demoted)
        ),
        AccessChange {
            clear: true,
            announce: true
        }
    );
    assert_eq!(
        access_change(
            Some(ServerSection::Members),
            Some(ServerSection::Bans),
            Some(ServerSection::Bans),
            &access(&demoted)
        ),
        AccessChange::default(),
        "said once per lost section"
    );
    assert_eq!(
        access_change(
            Some(ServerSection::Bans),
            Some(ServerSection::Bans),
            None,
            &access(&moderator)
        ),
        AccessChange::default()
    );

    // The open view.
    cx.update(dilla_desktop::install);
    let said = Rc::new(RefCell::new(Vec::<String>::new()));
    let (view, vcx) = cx.add_window_view(|window, cx| {
        ServerSettingsView::new(
            community,
            state_with(moderator.clone()),
            None,
            Clock::Fixed {
                now: 1_800_000_000,
                utc: true,
            },
            Some(ServerSection::Bans),
            window,
            cx,
        )
    });
    {
        let said = said.clone();
        vcx.update(|_, cx| {
            cx.subscribe(&view, move |_, e: &SettingsEvent, _| {
                if let SettingsEvent::Announce(m) = e {
                    said.borrow_mut().push(m.clone());
                }
            })
            .detach();
        });
    }
    vcx.run_until_parked();
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Bans)
    );
    let changed = dilla_desktop::strings::t("workspace.permissionChanged");
    // Read to a screen reader only (ServerSettings.tsx's polite live region), never a toast or other visible text.
    let read = |vcx: &mut gpui::VisualTestContext| {
        vcx.update(|window, cx| {
            (
                dilla_desktop_ui::a11y::announcement_seq(window, cx),
                dilla_desktop_ui::a11y::last_announcement(window, cx),
            )
        })
    };
    let (before, _) = read(vcx);
    view.update(vcx, |v, cx| v.set_state(state_with(demoted.clone()), cx));
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let (first, text) = read(vcx);
    assert_eq!(text.as_deref(), Some(changed));
    assert_ne!(first, before);
    assert!(said.borrow().is_empty(), "no toast");
    assert_eq!(
        view.read_with(vcx, |v, _| v.active()),
        Some(ServerSection::Members),
        "the first section still allowed"
    );
    view.update(vcx, |v, cx| v.set_state(state_with(demoted.clone()), cx));
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    assert_eq!(read(vcx).0, first, "said once");
    view.update(vcx, |v, cx| {
        v.set_state(state_with(CommunityAccess::default()), cx)
    });
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    assert_ne!(read(vcx).0, first, "a lost read says it too");
    assert!(said.borrow().is_empty(), "no toast");
}

/// SettingsFrame.css:6: the server settings and the user settings hand over to each other without the entrance, in both
/// directions (a nav item of the other scope); opening settings fresh from the shell animates.
#[cfg(feature = "automation")]
#[gpui::test]
fn a_settings_handoff_has_no_entrance_in_either_direction(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::app::{AppView, Launch};
    use dilla_desktop_ui::components::settings::frame::last_frame_was_handoff;
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures/shell/channel-view.json");
    let loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect("the shell fixture");
    cx.update(dilla_desktop::install);
    let (app, vcx) =
        cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
    vcx.run_until_parked();
    let click = |vcx: &mut gpui::VisualTestContext, selector: &'static str| {
        let at = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        vcx.simulate_click(at.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let handoff = |vcx: &mut gpui::VisualTestContext| {
        vcx.update(|window, cx| last_frame_was_handoff(window, cx))
    };
    assert_eq!(handoff(vcx), None, "nothing drawn yet");
    // Fresh from the shell: the server settings enter.
    click(vcx, "server-settings-open");
    click(vcx, "menu-item-settings");
    assert_eq!(
        app.read_with(vcx, |a, _| a.screen_name()),
        "server-settings"
    );
    assert_eq!(handoff(vcx), Some(false), "opened fresh");
    // Server -> user.
    // The redesign (plan 2026-12-17 Task 5): the audience switch moves between the two hosts.
    click(vcx, "audience-you");
    assert_eq!(app.read_with(vcx, |a, _| a.screen_name()), "settings");
    assert_eq!(
        handoff(vcx),
        Some(true),
        "the user settings replace the server's"
    );
    // User -> server.
    click(vcx, "audience-server");
    assert_eq!(
        app.read_with(vcx, |a, _| a.screen_name()),
        "server-settings"
    );
    assert_eq!(
        handoff(vcx),
        Some(true),
        "the server settings replace the user's"
    );
}

/// A read of a server with no configuration fills the form with the default draft: that is the form's start, not a change.
/// "Unsaved changes" (the footer) follows `dirty`, so it appears only after an edit.
#[gpui::test]
fn welcome_is_clean_after_load(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::bot_admin::WelcomeAnswer;
    let (body, cx) = body_in(cx, ServerSection::NewMembers);
    let draft = body.read_with(cx, |b, _| b.welcome.clone());
    let first = dilla_client::state::ChannelId([7; 16]);
    draft.borrow_mut().answer(
        1,
        1,
        Ok(WelcomeAnswer::Read {
            config: None,
            revision: 1,
        }),
        Some(first),
        false,
        "Midgard Crew",
    );
    body.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(draft.borrow().loaded);
    assert!(
        !draft.borrow().dirty("Midgard Crew"),
        "right after the load nothing is unsaved"
    );
    let field = body.read_with(cx, |b, _| b.welcome_template.clone());
    paste_into(cx, &field, "x");
    assert!(
        draft.borrow().dirty("Midgard Crew"),
        "typing makes the draft a change"
    );
}

/// `welcome` as a GPUI reference since desktop polish 1 (Jonas 2026-11-29).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_welcome() {
    dilla_parity::screen::assert_native_screen(
        &fixture("welcome"),
        "server-settings-welcome",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("server-settings/welcome differs from its golden shot: {e}"));
}

/// `welcome-b` as a GPUI reference since desktop polish 1 (Jonas 2026-11-29).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_welcome_b() {
    dilla_parity::screen::assert_native_screen(
        &fixture("welcome-b"),
        "server-settings-welcome-b",
        |_| {},
    )
    .unwrap_or_else(|e| panic!("server-settings/welcome-b differs from its golden shot: {e}"));
}

// ---- The Releases channel setting (Task 20) ----

/// A fixture copy in the temp directory, removed when the test is done with it.
#[cfg(feature = "automation")]
struct TempFixture(PathBuf);

#[cfg(feature = "automation")]
impl std::ops::Deref for TempFixture {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

#[cfg(feature = "automation")]
impl Drop for TempFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `name`'s fixture opened on the Bot section, where the Releases row lives since the settings redesign (Task 20): a copy
/// with the route changed, in the temp directory (one per test, so tests running together never share it), removed
/// when the returned guard drops (keep it until the app is closed).
#[cfg(feature = "automation")]
fn on_bot_page(name: &str, test: &str) -> TempFixture {
    let raw = std::fs::read_to_string(fixture(name)).expect("the fixture");
    let mut json: serde_json::Value = serde_json::from_str(&raw).expect("fixture JSON");
    json["route"] = serde_json::Value::String("/c/{midgard}/settings/bot".to_owned());
    let path = std::env::temp_dir().join(format!(
        "dilla-{name}-{test}-{}-bot.json",
        std::process::id()
    ));
    std::fs::write(&path, json.to_string()).expect("the fixture copy");
    TempFixture(path)
}

/// Scrolls the Bot page down to its Channels group, where the Releases row sits (below the window's first screen).
fn show_releases(app: &mut dilla_parity::Driver) {
    app.wait_for("bot-card", std::time::Duration::from_secs(60));
    app.scroll("bot-card", -3000.0);
    app.wait_idle();
}

/// The text on screen, line by line.
#[cfg(feature = "automation")]
fn lines_of(app: &mut dilla_parity::Driver) -> Vec<String> {
    app.text_lines().into_iter().map(|l| l.text).collect()
}

/// A server that cannot post releases says why the switch is held: the switch is off and disabled, and the reason is on
/// the row (the Bot is not installed; the instance runs no feed).
#[test]
#[cfg(feature = "automation")]
fn the_switch_shows_the_reason_when_unavailable() {
    use dilla_desktop::strings::t;
    let copy = on_bot_page(
        "releases-unavailable",
        "the_switch_shows_the_reason_when_unavailable",
    );
    let mut app = dilla_parity::Driver::launch_fixture(&copy, None, &[]);
    app.wait_idle();
    let tree = app.a11y_tree();
    let switch = tree
        .find("Switch", t("admin.releases.label"))
        .expect("the releases switch");
    assert!(switch.disabled, "the switch is held");
    assert_eq!(switch.toggled.as_deref(), Some("False"));
    show_releases(&mut app);
    assert!(lines_of(&mut app).contains(&t("admin.releases.noBot").to_owned()));
    drop(app);
    let copy2 = on_bot_page("channels", "the_switch_shows_the_reason_when_unavailable");
    let mut app = dilla_parity::Driver::launch_fixture(&copy2, None, &[]);
    app.wait_idle();
    show_releases(&mut app);
    let held = app
        .a11y_tree()
        .find("Switch", t("admin.releases.label"))
        .map(|n| n.disabled);
    assert_eq!(held, Some(true));
    assert!(lines_of(&mut app).contains(&t("admin.releases.unavailable").to_owned()));
}

/// Turning the channel off asks first (the channel stays, the confirm says so), and cancelling keeps the switch on.
#[test]
#[cfg(feature = "automation")]
fn turning_off_asks_first_and_keeps_the_channel() {
    use dilla_desktop::strings::{t, tf};
    let copy = on_bot_page("releases", "turning_off_asks_first_and_keeps_the_channel");
    let mut app = dilla_parity::Driver::launch_fixture(&copy, None, &[]);
    app.wait_idle();
    show_releases(&mut app);
    let on = |app: &mut dilla_parity::Driver| {
        app.a11y_tree()
            .find("Switch", t("admin.releases.label"))
            .and_then(|n| n.toggled.clone())
    };
    assert_eq!(on(&mut app).as_deref(), Some("True"));
    app.click("releases-switch");
    app.wait_idle();
    let said = lines_of(&mut app);
    assert!(said.contains(&t("admin.releases.off.title").to_owned()));
    assert!(
        said.iter().any(|l| {
            tf("admin.releases.off.body", &[("name", "releases")]).starts_with(l.as_str())
                && l.starts_with("#releases stays")
        }),
        "the confirm names the channel that stays: {said:?}"
    );
    app.press("escape");
    app.wait_idle();
    assert!(!lines_of(&mut app).contains(&t("admin.releases.off.title").to_owned()));
    assert_eq!(
        on(&mut app).as_deref(),
        Some("True"),
        "a cancelled confirm changes nothing"
    );
    assert!(
        lines_of(&mut app).iter().any(|l| l == "#releases"),
        "the channel is still in the Bot channels"
    );
}

/// The typed name is applied once the setting is on, by the channel id the setting holds, whether or not the channel has
/// reached the state yet (it arrives by event); a name that is the channel's own, or the default of a channel not yet
/// known, or empty, is not a rename.
#[test]
fn a_typed_name_is_applied_when_releases_turns_on() {
    use dilla_client::state::ChannelId;
    use dilla_client::state::server_admin::{ReleasesAvailability, ReleasesSettings};
    let on = ReleasesSettings {
        enabled: true,
        channel: Some(ChannelId([5; 16])),
        availability: ReleasesAvailability::Available,
    };
    let rename = |s: Option<&ReleasesSettings>, current: Option<&str>, typed: &str| {
        model::releases_rename(s, current, typed)
    };
    // The channel is not in the state yet: the id from the setting is used, the name is not dropped.
    assert_eq!(
        rename(Some(&on), None, "Release Notes"),
        Some((ChannelId([5; 16]), "release-notes".to_owned()))
    );
    assert_eq!(rename(Some(&on), None, "releases"), None);
    assert_eq!(
        rename(Some(&on), Some("releases"), "news"),
        Some((ChannelId([5; 16]), "news".to_owned()))
    );
    assert_eq!(rename(Some(&on), Some("news"), "news"), None);
    assert_eq!(rename(Some(&on), Some("news"), ""), None);
    let off = ReleasesSettings {
        enabled: false,
        ..on
    };
    assert_eq!(rename(Some(&off), None, "news"), None);
    assert_eq!(rename(None, None, "news"), None);
}

/// A refusal of the switch is announced (an alert), not only worded in the hint; the held switch carries its reason as its
/// description.
#[gpui::test]
fn a_failed_turn_on_is_announced(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::strings::tf;
    // The row is the Bot page's since the settings redesign (Task 20): the server settings open on Bot, whose page
    // draws the body's Releases row.
    cx.update(dilla_desktop::install);
    let community = dilla_client::state::CommunityId([1; 16]);
    let (view, vcx) = cx.add_window_view(|window, cx| {
        dilla_desktop::screens::server_settings::ServerSettingsView::new(
            community,
            std::sync::Arc::new(managed_state(community)),
            None,
            dilla_desktop::screens::shell::Clock::Local,
            Some(ServerSection::Bot),
            window,
            cx,
        )
    });
    vcx.run_until_parked();
    let body = view.read_with(vcx, |v, _| v.body());
    body.update(vcx, |b, cx| b.fail_releases("E_FORBIDDEN", cx));
    let said = tf("admin.releases.error.other", &[("code", "E_FORBIDDEN")]);
    vcx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();
    let alerts: Vec<String> = vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window
            .a11y_tree_update()
            .expect("a frame with accessibility on")
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == gpui::accesskit::Role::Alert)
            .filter_map(|(_, n)| n.label().map(str::to_owned))
            .collect()
    });
    assert!(alerts.contains(&said), "an alert says it: {alerts:?}");
}

/// The held switch carries its reason as its description.
#[test]
#[cfg(feature = "automation")]
fn the_held_switch_is_described_by_its_reason() {
    use dilla_desktop::strings::t;
    let copy = on_bot_page(
        "releases-unavailable",
        "the_held_switch_is_described_by_its_reason",
    );
    let mut app = dilla_parity::Driver::launch_fixture(&copy, None, &[]);
    app.wait_idle();
    let tree = app.a11y_tree();
    let switch = tree
        .find("Switch", t("admin.releases.label"))
        .expect("the switch");
    assert_eq!(
        switch.description.as_deref(),
        Some(t("admin.releases.noBot")),
        "the held switch says why"
    );
}

/// Off, the name field starts as `releases`.
#[test]
#[cfg(feature = "automation")]
fn the_name_field_defaults_to_releases() {
    use dilla_desktop::strings::t;
    let copy = on_bot_page(
        "releases-unavailable",
        "the_name_field_defaults_to_releases",
    );
    let mut app = dilla_parity::Driver::launch_fixture(&copy, None, &[]);
    app.wait_idle();
    let tree = app.a11y_tree();
    let field = tree
        .find("TextInput", t("admin.releases.name"))
        .expect("the name field");
    assert_eq!(field.value.as_deref(), Some("releases"));
}

/// The switch is a tab stop with a name and its state: Tab reaches it (on), Enter acts on it (it asks to stop).
#[test]
#[cfg(feature = "automation")]
fn the_switch_is_keyboard_operable_and_announced() {
    use dilla_desktop::strings::t;
    let copy = on_bot_page("releases", "the_switch_is_keyboard_operable_and_announced");
    let mut app = dilla_parity::Driver::launch_fixture(&copy, None, &[]);
    app.wait_idle();
    let mut reached = None;
    for _ in 0..40 {
        app.press("tab");
        let tree = app.a11y_tree();
        if let Some(n) = tree.focused()
            && n.role == "Switch"
            && n.name() == Some(t("admin.releases.label"))
        {
            reached = Some(n.toggled.clone());
            break;
        }
    }
    assert_eq!(
        reached,
        Some(Some("True".to_owned())),
        "Tab reaches the switch, which says it is on"
    );
    app.press("space");
    app.wait_idle();
    let said = lines_of(&mut app);
    assert!(
        said.contains(&t("admin.releases.off.title").to_owned()),
        "{said:?}"
    );
}

/// The Releases channel setting, on, in Server settings › Bot (the redesign moved it there from Channels): a GPUI-only
/// reference (`native/server-settings-releases`).
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_server_settings_releases() {
    dilla_parity::screen::assert_native_screen(
        &fixture("releases"),
        "server-settings-releases",
        show_releases,
    )
    .unwrap_or_else(|e| panic!("server-settings/releases differs from its golden shot: {e}"));
}

/// The setting where the Bot is not installed: held, with its reason.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn parity_server_settings_releases_unavailable() {
    dilla_parity::screen::assert_native_screen(
        &fixture("releases-unavailable"),
        "server-settings-releases-unavailable",
        show_releases,
    )
    .unwrap_or_else(|e| {
        panic!("server-settings/releases-unavailable differs from its golden shot: {e}")
    });
}

/// Overview's icon row (avatars Task 7): with no icon set Remove is not drawn; Change opens the crop dialog on the picked
/// file, and Save sets the icon of this server through the client's `set_icon` with the largest centred square, closing the
/// dialog.
#[gpui::test]
fn overview_icon_row_saves_through_set_icon(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::screens::picture_flow::{self, Op, TestPictures};
    use dilla_desktop_ui::components::crop_dialog::CropRect;
    use std::rc::Rc;

    let dir = std::env::temp_dir().join(format!("dilla-icon-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("tall.png");
    image::RgbaImage::from_pixel(20, 60, image::Rgba([40, 90, 200, 255]))
        .save(&png)
        .unwrap();
    let community = dilla_client::state::CommunityId([1; 16]);

    let (_body, cx) = body_in(cx, ServerSection::Overview);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let wid = cx.update(|window, _| window.window_handle().window_id());
    let pictures = Rc::new(TestPictures::default());
    cx.update(|_, cx| picture_flow::set_test_pictures(wid, pictures.clone(), cx));
    cx.run_until_parked();

    let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
        let at = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        cx.simulate_click(at.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    };
    assert!(cx.debug_bounds("server-icon-change").is_some());
    assert!(
        cx.debug_bounds("server-icon-remove").is_none(),
        "no icon is set, so there is nothing to remove"
    );

    *pictures.picked.borrow_mut() = Some(png.clone());
    click(cx, "server-icon-change");
    assert!(
        cx.debug_bounds("crop-save").is_some(),
        "the crop dialog opened"
    );
    click(cx, "crop-save");
    assert_eq!(
        *pictures.ops.borrow(),
        vec![Op::SetIcon {
            community,
            // The largest centred square of 20 x 60: 20 wide, from y = 20.
            crop: CropRect {
                x: 0,
                y: 20,
                side: 20
            },
            bytes: std::fs::metadata(&png).unwrap().len() as usize,
        }]
    );
    assert!(cx.debug_bounds("crop-save").is_none(), "the dialog closed");
}

/// With an icon set, Remove shows (`server-icon-remove`) and calls `remove_icon` for this server; while the client reports a
/// save step the row shows it.
#[gpui::test]
fn overview_icon_row_removes_through_remove_icon_and_shows_the_step(cx: &mut gpui::TestAppContext) {
    use dilla_client::state::avatars::PictureRef;
    use dilla_desktop::screens::picture_flow::{self, Op, TestPictures};
    use std::rc::Rc;

    let community = dilla_client::state::CommunityId([1; 16]);
    let mut state = managed_state(community);
    state.avatars.icons.insert(
        community,
        PictureRef {
            blob: [9; 32],
            animated: false,
            ready: false,
        },
    );
    let (_body, cx) = body_with(cx, ServerSection::Overview, state);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let wid = cx.update(|window, _| window.window_handle().window_id());
    let pictures = Rc::new(TestPictures::default());
    cx.update(|_, cx| picture_flow::set_test_pictures(wid, pictures.clone(), cx));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("picture-progress").is_none(),
        "no save is running"
    );
    let at = cx
        .debug_bounds("server-icon-remove")
        .expect("Remove shows with an icon set");
    cx.simulate_click(at.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(*pictures.ops.borrow(), vec![Op::RemoveIcon(community)]);
}

/// A save step the client publishes for this server's icon is drawn on the row.
#[gpui::test]
fn overview_icon_row_shows_the_client_s_save_step(cx: &mut gpui::TestAppContext) {
    use dilla_client::state::avatars::SaveStep;
    let community = dilla_client::state::CommunityId([1; 16]);
    let mut state = managed_state(community);
    state
        .avatars
        .icon_saving
        .insert(community, SaveStep::Uploading);
    let (_body, cx) = body_with(cx, ServerSection::Overview, state);
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("picture-progress").is_some(),
        "the step is on the row"
    );
}

// ---- Server settings > Emoji (emoji and link previews, Task 7) ----------------------------------------------------------

#[cfg(feature = "automation")]
const EMOJI_UPLOADER: dilla_client::state::UserId = dilla_client::state::UserId([5; 16]);

/// A managed server whose catalog holds `names` (each added by Mira) and whose members are read.
#[cfg(feature = "automation")]
fn emoji_state(names: &[String]) -> dilla_client::state::AppState {
    use dilla_client::state::emoji::CustomEmoji;
    let community = dilla_client::state::CommunityId([1; 16]);
    let mut state = managed_state(community);
    state.members.insert(
        community,
        vec![dilla_client::state::Member {
            user_id: EMOJI_UPLOADER,
            username: "mira".to_owned(),
            display: "Mira".to_owned(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        }],
    );
    state.emoji.catalogs.insert(
        community,
        names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let mut id = [0u8; 16];
                id[..2].copy_from_slice(&(i as u16 + 1).to_be_bytes());
                CustomEmoji {
                    id,
                    name: n.clone(),
                    shown: n.clone(),
                    animated: false,
                    uploader: EMOJI_UPLOADER,
                    ready: None,
                    bad: false,
                }
            })
            .collect(),
    );
    state
}

#[cfg(feature = "automation")]
type EmojiBody<'a> = (
    gpui::Entity<dilla_desktop::screens::server_settings::Body>,
    &'a mut gpui::VisualTestContext,
    std::rc::Rc<dilla_desktop::screens::server_settings::emoji::TestEmoji>,
);

/// The Emoji section over `state`, acting on a recorder in place of a client; Reduce Motion on (the test clock never moves).
#[cfg(feature = "automation")]
fn emoji_body(
    cx: &mut gpui::TestAppContext,
    state: dilla_client::state::AppState,
) -> EmojiBody<'_> {
    use dilla_desktop::screens::server_settings::emoji::TestEmoji;
    let (body, cx) = body_with(cx, ServerSection::Emoji, state);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let test = std::rc::Rc::new(TestEmoji::default());
    body.update(cx, |b, _| b.set_test_emoji(test.clone()));
    cx.run_until_parked();
    (body, cx, test)
}

#[cfg(feature = "automation")]
fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(at.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

/// A PNG of `w` x `h`.
#[cfg(feature = "automation")]
fn emoji_png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        w,
        h,
        image::Rgba([200, 60, 90, 255]),
    ))
    .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
    .unwrap();
    out
}

#[cfg(feature = "automation")]
fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| (*n).to_owned()).collect()
}

/// The rows show each emoji's name between colons and who added it, the header its count of 250, and a manager the
/// buttons: Add emoji and a Remove on every row.
#[cfg(feature = "automation")]
#[gpui::test]
fn emoji_section_lists_rows_and_counts(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::screens::server_settings::emoji::EmojiRow;
    let (body, cx, _) = emoji_body(cx, emoji_state(&names(&["party", "wave"])));
    let rows = body.read_with(cx, |b, _| b.emoji_rows());
    assert_eq!(
        rows,
        vec![
            EmojiRow {
                shown: "party".into(),
                uploader: "Mira".into()
            },
            EmojiRow {
                shown: "wave".into(),
                uploader: "Mira".into()
            },
        ]
    );
    for id in [
        "emoji-count",
        "emoji-add",
        "emoji-row-0",
        "emoji-row-1",
        "emoji-remove-0",
        "emoji-remove-1",
    ] {
        assert!(cx.debug_bounds(id).is_some(), "{id} is drawn");
    }
    assert!(cx.debug_bounds("emoji-row-2").is_none());
    assert_eq!(
        dilla_desktop::strings::tf("emoji.count", &[("n", "2")]),
        "2 of 250"
    );
}

/// Only a holder of Manage server adds or removes: a member who added an emoji themselves sees the rows and neither button
/// (the uploader has no right of their own).
#[cfg(feature = "automation")]
#[gpui::test]
fn a_member_sees_no_add_and_no_remove(cx: &mut gpui::TestAppContext) {
    let community = dilla_client::state::CommunityId([1; 16]);
    let mut state = emoji_state(&names(&["party"]));
    state.account.user_id = Some(EMOJI_UPLOADER);
    state.roles.access.insert(
        community,
        dilla_client::features::roles::rank::access_of(0, 0, false),
    );
    let (_body, cx, _) = emoji_body(cx, state);
    assert!(cx.debug_bounds("emoji-row-0").is_some());
    assert!(cx.debug_bounds("emoji-add").is_none());
    assert!(cx.debug_bounds("emoji-remove-0").is_none());
}

/// Add emoji opens the file; the dialog previews the processed picture at 20, 28 and 48 px, fills the name from the file's
/// name, and Save hands the file and the name to the client's `add`, then closes.
#[cfg(feature = "automation")]
#[gpui::test]
fn add_emoji_previews_three_sizes_and_saves_through_add(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::screens::server_settings::emoji::Op;
    let (body, cx, test) = emoji_body(cx, emoji_state(&[]));
    let png = emoji_png(40, 20);
    *test.picked.borrow_mut() = Some(("party parrot!.png".to_owned(), png.clone()));
    click(cx, "emoji-add");
    assert!(body.read_with(cx, |b, _| b.emoji_dialog_open()));
    let previews = ["emoji-preview-0", "emoji-preview-1", "emoji-preview-2"];
    let sides: Vec<f32> = previews
        .iter()
        .map(|id| f32::from(cx.debug_bounds(id).expect("a preview is drawn").size.width))
        .collect();
    assert_eq!(sides, vec![20.0, 28.0, 48.0]);
    let field = body.read_with(cx, |b, _| b.emoji_name_field());
    assert_eq!(
        field.read_with(cx, |s, _| s.value().to_string()),
        "party_parrot_"
    );
    assert!(test.ops.borrow().is_empty(), "nothing is sent before Save");
    click(cx, "emoji-save");
    assert_eq!(
        *test.ops.borrow(),
        vec![Op::Add {
            name: "party_parrot_".to_owned(),
            bytes: png.len()
        }]
    );
    assert!(!body.read_with(cx, |b, _| b.emoji_dialog_open()));
}

/// The dialog never suggests a name the catalog holds (case-folded): a file named after one gets the next free one,
/// `party_2`, then `party_3`.
#[cfg(feature = "automation")]
#[gpui::test]
fn the_suggested_name_is_the_next_free_one(cx: &mut gpui::TestAppContext) {
    let (body, cx, test) = emoji_body(cx, emoji_state(&names(&["party", "party_2"])));
    *test.picked.borrow_mut() = Some(("PARTY.png".to_owned(), emoji_png(16, 16)));
    click(cx, "emoji-add");
    let field = body.read_with(cx, |b, _| b.emoji_name_field());
    assert_eq!(field.read_with(cx, |s, _| s.value().to_string()), "PARTY_3");
    assert!(cx.debug_bounds("emoji-error").is_none());
    assert_eq!(body.read_with(cx, |b, _| b.emoji_error()), None);
    click(cx, "emoji-save");
    assert_eq!(
        *test.ops.borrow(),
        vec![dilla_desktop::screens::server_settings::emoji::Op::Add {
            name: "PARTY_3".to_owned(),
            bytes: emoji_png(16, 16).len()
        }]
    );
}

/// A name the catalog holds already (case-folded) is refused as it is typed, on the error line with the strings' text,
/// before any Save; a free name clears it, and a taken one is never sent.
#[cfg(feature = "automation")]
#[gpui::test]
fn a_taken_name_is_refused_as_it_is_typed(cx: &mut gpui::TestAppContext) {
    let (body, cx, test) = emoji_body(cx, emoji_state(&names(&["party"])));
    *test.picked.borrow_mut() = Some(("wave.png".to_owned(), emoji_png(16, 16)));
    click(cx, "emoji-add");
    assert!(cx.debug_bounds("emoji-error").is_none());
    let field = body.read_with(cx, |b, _| b.emoji_name_field());
    cx.update(|window, cx| field.update(cx, |s, cx| s.set_value("", window, cx)));
    paste_into(cx, &field, "PARTY");
    assert_eq!(
        body.read_with(cx, |b, _| b.emoji_error()),
        Some("emoji.error.taken"),
        "refused as it is typed, with no Save"
    );
    assert!(cx.debug_bounds("emoji-error").is_some());
    click(cx, "emoji-save");
    assert!(test.ops.borrow().is_empty(), "a taken name is not sent");
    assert!(body.read_with(cx, |b, _| b.emoji_dialog_open()));
    paste_into(cx, &field, "_time");
    assert_eq!(
        field.read_with(cx, |s, _| s.value().to_string()),
        "PARTY_time"
    );
    assert_eq!(
        body.read_with(cx, |b, _| b.emoji_error()),
        None,
        "a free name clears it"
    );
}

/// The client's refusal lands on the same line, and the dialog stays for another try.
#[cfg(feature = "automation")]
#[gpui::test]
fn a_refusal_of_the_client_shows_its_line(cx: &mut gpui::TestAppContext) {
    use dilla_client::features::emoji::EmojiError;
    let (body, cx, test) = emoji_body(cx, emoji_state(&[]));
    test.add.set(Err(EmojiError::Forbidden));
    *test.picked.borrow_mut() = Some(("wave.png".to_owned(), emoji_png(16, 16)));
    click(cx, "emoji-add");
    click(cx, "emoji-save");
    assert_eq!(
        body.read_with(cx, |b, _| b.emoji_error()),
        Some("emoji.error.forbidden")
    );
    assert!(body.read_with(cx, |b, _| b.emoji_dialog_open()));
}

/// A file the picture pipeline refuses is told at once, and Save stays disabled.
#[cfg(feature = "automation")]
#[gpui::test]
fn a_file_that_is_no_image_shows_the_format_line(cx: &mut gpui::TestAppContext) {
    let (body, cx, test) = emoji_body(cx, emoji_state(&[]));
    *test.picked.borrow_mut() = Some(("notes.png".to_owned(), b"not an image".to_vec()));
    click(cx, "emoji-add");
    assert_eq!(
        body.read_with(cx, |b, _| b.emoji_error()),
        Some("emoji.error.format")
    );
    assert!(cx.debug_bounds("emoji-preview-0").is_none());
    click(cx, "emoji-save");
    assert!(test.ops.borrow().is_empty());
}

/// Remove asks first; confirming calls `remove` with the emoji; the row's Remove alone sends nothing.
#[cfg(feature = "automation")]
#[gpui::test]
fn remove_asks_then_calls_remove(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::screens::server_settings::emoji::Op;
    let state = emoji_state(&names(&["party", "wave"]));
    let second = state.emoji.catalogs[&dilla_client::state::CommunityId([1; 16])][1].id;
    let (body, cx, test) = emoji_body(cx, state);
    click(cx, "emoji-remove-1");
    assert_eq!(
        body.read_with(cx, |b, _| b.emoji_confirming()),
        Some(second)
    );
    assert!(test.ops.borrow().is_empty(), "the press only asks");
    click(cx, "emoji-remove-confirm");
    assert_eq!(*test.ops.borrow(), vec![Op::Remove(second)]);
    assert_eq!(body.read_with(cx, |b, _| b.emoji_confirming()), None);
}

/// At 250 emoji Add emoji is disabled: pressing it opens nothing and takes no file.
#[cfg(feature = "automation")]
#[gpui::test]
fn add_is_disabled_at_250(cx: &mut gpui::TestAppContext) {
    let all: Vec<String> = (0..250).map(|i| format!("e{i}")).collect();
    let (body, cx, test) = emoji_body(cx, emoji_state(&all));
    *test.picked.borrow_mut() = Some(("one_more.png".to_owned(), emoji_png(16, 16)));
    click(cx, "emoji-add");
    assert!(!body.read_with(cx, |b, _| b.emoji_dialog_open()));
    assert!(test.picked.borrow().is_some(), "no file was taken");
}

/// Wire 10 (`native/server-settings-emoji`): Midgard's Emoji section for its owner: three emoji with their
/// pictures, names and uploader, the count of 250 and Add emoji.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_emoji() {
    dilla_parity::screen::assert_native_screen(&fixture("emoji"), "server-settings-emoji", |app| {
        app.wait_idle();
    })
    .unwrap_or_else(|e| panic!("native/server-settings-emoji differs from its golden shot: {e}"));
}

/// Wire 10 (`native/server-settings-emoji-add`): Add emoji on a picked PNG (`emoji-sim pick`): the dialog
/// with the processed picture and the name filled from the file's, "cheers".
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_emoji_add() {
    dilla_parity::screen::assert_native_screen(
        &fixture("emoji-add"),
        "server-settings-emoji-add",
        |app| {
            app.wait_idle();
            assert_eq!(app.request("emoji-sim pick"), "ok");
            app.wait_idle();
        },
    )
    .unwrap_or_else(|e| {
        panic!("native/server-settings-emoji-add differs from its golden shot: {e}")
    });
}

// ---- settings redesign Task 22: the sections and states with no golden yet ----
//
// GPUI goldens under `native/`, made on Linux as every native golden is (TOLERANCES.md "macOS"): each stays ignored until
// its golden is blessed there, then its ignore goes.

fn redesign_native(name: &str, golden: &str, prepare: impl FnOnce(&mut dilla_parity::Driver)) {
    dilla_parity::screen::assert_native_screen(&fixture(name), golden, |app| {
        app.wait_idle();
        prepare(app);
        app.wait_idle();
    })
    .unwrap_or_else(|e| panic!("native/{golden} differs from its golden shot: {e}"));
}

/// Roles with every permission group open (`docs/design/settings-redesign/shots/server-05b-roles-all-open.png`): Expand
/// all once.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_roles_all_open() {
    redesign_native("roles", "server-settings-roles-all-open", |app| {
        app.click("roles-expand-all");
    });
}

/// Roles with every permission group closed (`shots/server-05c-roles-all-closed.png`): Expand all, then Collapse all.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_roles_all_closed() {
    redesign_native("roles", "server-settings-roles-all-closed", |app| {
        app.click("roles-expand-all");
        app.wait_idle();
        app.click("roles-expand-all");
    });
}

/// The member's server view (`shots/states.png`, access): Mira, a member with no admin permission, opens Midgard's
/// settings; the nav holds only what a member may open.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    ignore = "references are Linux and macOS only"
)]
fn native_server_settings_member_view() {
    redesign_native("overview-member", "server-settings-member-view", |_| {});
}
