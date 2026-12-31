//! Task 4: the section map. The two nav trees (You, one server) as design §2 draws them, the permission gating, the groups
//! that are not drawn when empty, the old routes (ruling R6), the wide sections, and the merged sections (Devices & sync,
//! Emoji & GIFs, New members) still drawing every row they took in, on the same drafts and handlers.

use dilla_client::state::server_admin::Access;
use dilla_desktop::router::{HostSection, Route, ServerSection, UserSection};
use dilla_desktop::screens::server_settings::model;
use dilla_desktop::screens::settings_map::{self, NavEntry};
use dilla_desktop::slots::SectionId;
use dilla_desktop::strings::t;
use dilla_desktop_ui::IconName;

use crate::support::{self, COMMUNITY};

fn member() -> Access {
    Access {
        loaded: true,
        ..Access::default()
    }
}

fn owner() -> Access {
    dilla_client::features::server_admin::access_of(0, 0, true)
}

fn sections(entries: &[NavEntry]) -> Vec<SectionId> {
    entries.iter().map(|e| e.section).collect()
}

fn labels(entries: &[NavEntry], is_owner: bool) -> Vec<&'static str> {
    entries
        .iter()
        .map(|e| settings_map::label(e.section, is_owner))
        .collect()
}

/// The group headings a list draws, in order (the danger entry has a rule, not a heading).
fn headings(entries: &[NavEntry]) -> Vec<&'static str> {
    settings_map::headings(entries).into_iter().map(t).collect()
}

// ---- routes ----

/// Design §2, You: Account (Profile, Sign-in, Devices & sync), App (Notifications, Voice & audio, Keyboard, Appearance),
/// Privacy & safety (Privacy, Safety numbers), Support (About & updates, Diagnostics), with the design's icons.
#[test]
fn you_sections_in_design_order_with_groups() {
    use UserSection::*;
    let entries = settings_map::you_entries();
    // Plan 2026-12-17-settings-redesign Task 4: 11 You sections (10, less Sync, plus Safety numbers and About).
    assert_eq!(UserSection::ALL.len(), 11);
    assert_eq!(
        sections(entries),
        [
            Profile,
            Signin,
            Devices,
            Notifications,
            Voice,
            Keyboard,
            Appearance,
            Privacy,
            SafetyNumbers,
            About,
            Diagnostics
        ]
        .map(SectionId::User)
    );
    assert_eq!(
        labels(entries, false),
        [
            "Profile",
            "Sign-in",
            "Devices & sync",
            "Notifications",
            "Voice & audio",
            "Keyboard",
            "Appearance",
            "Privacy",
            "Safety numbers",
            "About & updates",
            "Diagnostics"
        ]
    );
    let groups: Vec<&str> = entries.iter().map(|e| t(e.group)).collect();
    assert_eq!(
        groups,
        [
            "Account",
            "Account",
            "Account",
            "App",
            "App",
            "App",
            "App",
            "Privacy & safety",
            "Privacy & safety",
            "Support",
            "Support"
        ]
    );
    assert_eq!(
        headings(entries),
        ["Account", "App", "Privacy & safety", "Support"]
    );
    assert_eq!(
        entries.iter().map(|e| e.icon).collect::<Vec<_>>(),
        [
            IconName::User,
            IconName::Lock,
            IconName::Monitor,
            IconName::Bell,
            IconName::Mic,
            IconName::Keyboard,
            IconName::Eye,
            IconName::EyeOff,
            IconName::ShieldCheck,
            IconName::Info,
            IconName::Activity
        ]
    );
    assert!(entries.iter().all(|e| !e.danger));
    // Every You section has its entry, once.
    for s in UserSection::ALL {
        assert_eq!(
            entries
                .iter()
                .filter(|e| e.section == SectionId::User(*s))
                .count(),
            1,
            "{s:?}"
        );
    }
}

/// Ruling R6: saved links and old routes keep working. `/settings/sync` opens Devices & sync at its Sync group, `gifs`
/// Emoji & GIFs at GIFs, `welcome` and `joinRoles` New members at their groups. The old ids are no section of their own.
#[test]
fn old_ids_route_to_merged_sections_with_anchor() {
    assert_eq!(
        Route::parse_with_anchor("/settings/sync"),
        (Route::Settings(Some(UserSection::Devices)), Some("sync"))
    );
    assert_eq!(
        Route::parse("/settings/sync"),
        Route::Settings(Some(UserSection::Devices))
    );
    let base = Route::ServerSettings {
        community: COMMUNITY,
        section: None,
    }
    .path();
    for (old, section, anchor) in [
        ("gifs", ServerSection::Emoji, "gifs"),
        ("welcome", ServerSection::NewMembers, "welcome"),
        ("joinRoles", ServerSection::NewMembers, "join-role"),
    ] {
        let want = Route::ServerSettings {
            community: COMMUNITY,
            section: Some(section),
        };
        assert_eq!(
            Route::parse_with_anchor(&format!("{base}/{old}")),
            (want.clone(), Some(anchor)),
            "{old}"
        );
        assert_eq!(Route::parse(&format!("{base}/{old}")), want, "{old}");
        assert_eq!(ServerSection::from_id(old), None, "{old} is no section");
    }
    assert_eq!(UserSection::from_id("sync"), None);
    // A section's own id carries no anchor, and every section's route round-trips.
    let devices = Route::Settings(Some(UserSection::Devices));
    assert_eq!(devices.path(), "/settings/devices");
    assert_eq!(Route::parse_with_anchor(&devices.path()), (devices, None));
    for s in UserSection::ALL {
        let r = Route::Settings(Some(*s));
        assert_eq!(Route::parse_with_anchor(&r.path()), (r, None));
    }
    for s in ServerSection::ALL {
        let r = Route::ServerSettings {
            community: COMMUNITY,
            section: Some(*s),
        };
        assert_eq!(Route::parse_with_anchor(&r.path()), (r, None));
    }
    // The shell's "Turn on sync" prompt opens Devices & sync.
    assert_eq!(
        dilla_desktop::screens::user_settings::sync::open_route(),
        Route::Settings(Some(UserSection::Devices))
    );
}

// ---- server nav ----

/// Design §2, a server: Server (Overview, Channels, Emoji & GIFs), People (Members, Roles, Self-service roles, Invites),
/// Bot (Bot, Music, New members), Moderation (Bans, Moderation log), then the danger entry, the owner's "Ownership".
#[test]
fn owner_server_entries_in_design_order() {
    use ServerSection::*;
    // Plan 2026-12-17-settings-redesign Task 4: 13 Server sections (15, less GIFs, Welcome and Join roles, plus New
    // members).
    assert_eq!(ServerSection::ALL.len(), 13);
    let entries = settings_map::server_entries(&owner(), true);
    assert_eq!(
        sections(&entries),
        [
            Overview,
            Channels,
            Emoji,
            Members,
            Roles,
            SelfRoles,
            Invites,
            Bot,
            Music,
            NewMembers,
            Bans,
            ModerationLog,
            Danger
        ]
        .map(SectionId::Server)
    );
    assert_eq!(
        labels(&entries, true),
        [
            "Overview",
            "Channels",
            "Emoji & GIFs",
            "Members",
            "Roles",
            "Self-service roles",
            "Invites",
            "Bot",
            "Music",
            "New members",
            "Bans",
            "Moderation log",
            "Ownership"
        ]
    );
    assert_eq!(
        headings(&entries),
        ["Server", "People", "Bot", "Moderation"]
    );
    assert_eq!(
        entries.iter().map(|e| e.icon).collect::<Vec<_>>(),
        [
            IconName::Server,
            IconName::Hash,
            IconName::Smile,
            IconName::Users,
            IconName::Shield,
            IconName::UserCheck,
            IconName::Link,
            IconName::Bot,
            IconName::Music,
            IconName::UserPlus,
            IconName::Ban,
            IconName::List,
            IconName::Crown
        ]
    );
    let last = entries.last().expect("the danger entry");
    assert!(last.danger);
    assert!(entries[..entries.len() - 1].iter().all(|e| !e.danger));
}

/// Review focus 3: the nav follows the access, and a group whose items are all hidden is not drawn. A member sees Members,
/// Self-service roles and Leave server: the People heading and the danger rule only, no Server, Bot or Moderation. One
/// with Ban members only gains Moderation (Bans), not the Moderation log. Before the access is read (or with no server
/// open, ruling R7) there is no server entry at all.
#[test]
fn nav_follows_access_and_hides_empty_groups() {
    use ServerSection::*;
    let entries = settings_map::server_entries(&member(), false);
    assert_eq!(
        sections(&entries),
        [Members, SelfRoles, Danger].map(SectionId::Server)
    );
    assert_eq!(
        labels(&entries, false),
        ["Members", "Self-service roles", "Leave server"]
    );
    assert_eq!(headings(&entries), ["People"]);
    assert!(entries.last().is_some_and(|e| e.danger), "the danger rule");
    let groups: Vec<&str> = entries.iter().map(|e| e.group).collect();
    for hidden in [
        "settingsRedesign.nav.group.server",
        "settingsRedesign.nav.group.bot",
        "settingsRedesign.nav.group.moderation",
    ] {
        assert!(!groups.contains(&hidden), "{hidden}");
    }
    // The danger entry's icon follows who it is for.
    assert_eq!(entries.last().map(|e| e.icon), Some(IconName::LogOut));

    let bans = Access {
        ban_members: true,
        ..member()
    };
    let entries = settings_map::server_entries(&bans, false);
    assert_eq!(
        sections(&entries),
        [Members, SelfRoles, Bans, Danger].map(SectionId::Server)
    );
    assert_eq!(headings(&entries), ["People", "Moderation"]);
    assert!(!sections(&entries).contains(&SectionId::Server(ModerationLog)));

    // New members follows Manage server alone (its join-role group also needs Manage roles, inside the section).
    let manage = Access {
        manage_community: true,
        ..member()
    };
    let entries = settings_map::server_entries(&manage, false);
    assert!(sections(&entries).contains(&SectionId::Server(NewMembers)));
    assert!(sections(&entries).contains(&SectionId::Server(Emoji)));
    assert!(!sections(&entries).contains(&SectionId::Server(Roles)));
    assert_eq!(headings(&entries), ["Server", "People", "Bot"]);

    assert!(settings_map::server_entries(&Access::default(), false).is_empty());
    assert!(settings_map::server_entries(&Access::default(), true).is_empty());
}

// ---- layout ----

/// Design §2: the wide sections (920 column) are Channels, Members, Roles, Bans and Moderation log; Privacy and
/// Diagnostics no longer are. The server settings' frame asks the same map.
#[test]
fn wide_sections_are_the_five() {
    use ServerSection::*;
    let wide: Vec<SectionId> = UserSection::ALL
        .iter()
        .map(|s| SectionId::User(*s))
        .chain(ServerSection::ALL.iter().map(|s| SectionId::Server(*s)))
        .filter(|s| settings_map::wide(*s))
        .collect();
    assert_eq!(
        wide,
        [Channels, Members, Roles, Bans, ModerationLog].map(SectionId::Server)
    );
    for s in ServerSection::ALL {
        assert_eq!(model::wide(*s), settings_map::wide(SectionId::Server(*s)));
    }
    assert!(!settings_map::wide(SectionId::User(UserSection::Privacy)));
    assert!(!settings_map::wide(SectionId::User(
        UserSection::Diagnostics
    )));
    assert!(settings_map::wide(SectionId::Host(HostSection::Reports)));
}

// ---- old values survive the merge ----

#[cfg(feature = "automation")]
fn sync_fixture(name: &str) -> dilla_desktop::fixture::Fixture {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../parity/fixtures/user-settings")
        .join(format!("{name}.json"));
    dilla_desktop::fixture::Fixture::load(&path, None).expect("the sync fixture")
}

/// The Sync row's hint: the accessible description of the row labelled "Sync" (Task 8: the status sentence moved there).
#[cfg(feature = "automation")]
fn sync_hint(vcx: &mut gpui::VisualTestContext) -> String {
    let _ = support::tree_now(vcx);
    vcx.update(|window, _| {
        let update = window.a11y_tree_update().expect("accessibility is on");
        update
            .nodes
            .iter()
            .find(|(_, n)| {
                n.label() == Some(t("settingsRedesign.sync.label"))
                    && format!("{:?}", n.role()) == "Label"
            })
            .and_then(|(_, n)| n.description().map(str::to_owned))
            .unwrap_or_default()
    })
}

/// Devices & sync draws the devices, then the Sync rows, on the state and handlers the Sync section had: the existing
/// `sync-on` fixture (routed by its old `/settings/sync`) shows when it last synced, Sync now and the History backup row;
/// `sync-off` offers Turn on sync, which opens the same recovery-key dialog (`Sync::turn_on` on confirm).
#[cfg(feature = "automation")]
#[gpui::test]
fn sync_rows_keep_their_prefs_in_devices(cx: &mut gpui::TestAppContext) {
    let on = sync_fixture("sync-on");
    assert_eq!(on.route, Route::Settings(Some(UserSection::Devices)));
    let (_view, vcx) = support::user_view(cx, UserSection::Devices, on.state.clone(), on.now);
    let tree = support::tree_now(vcx);
    assert!(
        support::says(&tree, t("devices.title")),
        "the devices first"
    );
    // Task 8: the status sentence is the Sync row's hint (its description), no longer its label.
    assert!(
        sync_hint(vcx).contains("Synced 5 minutes ago"),
        "the sync line"
    );
    assert!(tree.has("Button", t("sync.now")), "Sync now");
    assert!(support::says(&tree, t("sync.archive")), "History backup");
    vcx.update(|window, _| window.remove_window());

    let off = sync_fixture("sync-off");
    assert_eq!(off.route, Route::Settings(Some(UserSection::Devices)));
    let (_view, vcx) = support::user_view(cx, UserSection::Devices, off.state.clone(), off.now);
    let tree = support::tree_now(vcx);
    // Off: the hint is offHint alone (Task 8 fix 1); the Off tag says it is off (said first where the row says its tag).
    let hint = sync_hint(vcx);
    let tagged = format!("{}. ", t("settingsRedesign.sync.off"));
    assert_eq!(
        hint.strip_prefix(tagged.as_str()).unwrap_or(&hint),
        t("settingsRedesign.sync.offHint"),
        "{hint:?}"
    );
    assert_eq!(
        dilla_desktop::screens::user_settings::sync::tag_of(&off.state.account.sync).0,
        t("settingsRedesign.sync.off")
    );
    assert!(
        !support::says(&tree, t("sync.archive")),
        "no backup while off"
    );
    support::click_node(vcx, "Button", t("sync.turnOn"));
    let tree = support::tree_now(vcx);
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.modal && n.label.as_deref() == Some(t("sync.turnOn"))),
        "the recovery-key dialog opened over Devices: {:?}",
        tree.nodes
            .iter()
            .filter(|n| n.modal || n.role == "Dialog")
            .map(|n| (n.role.clone(), n.label.clone()))
            .collect::<Vec<_>>()
    );
}

/// Emoji & GIFs draws the custom emoji, then the GIFs body on the GIFs state and handlers it had: the masked key's Replace
/// and Remove, and Replace opens the key field and its Save.
#[gpui::test]
fn gifs_rows_keep_their_api_in_emoji(cx: &mut gpui::TestAppContext) {
    use dilla_client::state::server_admin::{GifRating, GifSettings};
    let mut state = support::managed_state(COMMUNITY);
    state.server_admin.gifs.insert(
        COMMUNITY,
        GifSettings {
            on: true,
            rating: GifRating::Pg,
        },
    );
    let (_body, vcx) = support::server_body(cx, ServerSection::Emoji, state);
    let tree = support::tree_now(vcx);
    assert!(
        support::says(&tree, t("settingsRedesign.emojiGifs.group.emoji")),
        "the emoji first"
    );
    assert!(
        support::says(&tree, t("settingsRedesign.emojiGifs.group.gifs")),
        "then the GIFs"
    );
    assert!(tree.has("Button", t("settingsRedesign.emojiGifs.replace")));
    assert!(tree.has("Button", t("settingsRedesign.emojiGifs.remove")));
    support::click_node(vcx, "Button", t("settingsRedesign.emojiGifs.replace"));
    let tree = support::tree_now(vcx);
    assert!(tree.has("Button", t("gif.settings.save")), "the key form");
}

/// New members draws the Welcome group, then the Join role group, on their own drafts (what the footer saves): the
/// Welcome settings are read on open (no Load step), typing in the welcome template changes the Welcome draft, and the
/// join role select is drawn on the Join role draft. Without Manage roles the join role control stays, off.
#[gpui::test]
fn welcome_and_join_rows_keep_their_api_in_new_members(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::screens::server_settings::Body;
    use dilla_desktop::screens::server_settings::body::JoinRoleSetting;
    // The Join role draft read on the server's installation: whether its select is drawn.
    fn join_select(body: &gpui::Entity<Body>, vcx: &mut gpui::VisualTestContext) -> bool {
        let join = body.read_with(vcx, |b, _| b.join_role.clone());
        {
            let mut d = join.borrow_mut();
            d.reading = false;
            d.read_permitted = true;
            d.loaded = Some(Some(JoinRoleSetting {
                role: None,
                installation: [4; 16],
            }));
        }
        body.update(vcx, |_, cx| cx.notify());
        support::tree_now(vcx)
            .find("ComboBox", t("settingsRedesign.newMembers.joinRole"))
            .is_some_and(|n| !n.disabled)
    }

    let (body, vcx) = support::server_body(
        cx,
        ServerSection::NewMembers,
        support::managed_state(COMMUNITY),
    );
    let tree = support::tree_now(vcx);
    assert!(
        !tree.has("Button", t("admin.bot.welcomeSettings.load")),
        "no Load step"
    );
    assert!(
        tree.has("ComboBox", t("settingsRedesign.newMembers.channel")),
        "Welcome, read on open"
    );
    assert!(join_select(&body, vcx), "the join role select");
    let join = body.read_with(vcx, |b, _| b.join_role.clone());
    assert!(join.borrow().permitted, "the owner may set it");

    // The Welcome draft takes what is typed.
    let (welcome, field) =
        body.read_with(vcx, |b, _| (b.welcome.clone(), b.welcome_template.clone()));
    welcome.borrow_mut().loaded = true;
    body.update(vcx, |_, cx| cx.notify());
    vcx.run_until_parked();
    support::paste_into(vcx, &field, "hello");
    assert!(welcome.borrow().template.contains("hello"));
    vcx.update(|window, _| window.remove_window());

    // Manage server without Manage roles: the Welcome group, and the join role control off.
    let mut state = support::managed_state(COMMUNITY);
    state.roles.access.insert(
        COMMUNITY,
        dilla_client::features::roles::rank::access_of(
            u64::from(dilla_client::features::roles::perm::MANAGE_COMMUNITY),
            1,
            false,
        ),
    );
    let (body, vcx) = support::server_body(cx, ServerSection::NewMembers, state);
    let tree = support::tree_now(vcx);
    assert!(tree.has("ComboBox", t("settingsRedesign.newMembers.channel")));
    assert!(
        tree.find("ComboBox", t("settingsRedesign.newMembers.joinRole"))
            .is_some_and(|n| n.disabled),
        "the join role control stays, off"
    );
    assert!(!join_select(&body, vcx), "no usable join role select");
}
