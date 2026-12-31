//! Settings redesign Task 21: every search anchor is drawn where it says, under a label from the copy, with static words;
//! the anchor table's rows are found by their words; every confirm dialog names its tone; no product code reads a key
//! the redesign retired.

use std::path::{Path, PathBuf};

// The settings redesign tests' helpers (the tree, clicks by name).
#[cfg(feature = "automation")]
#[path = "settings_redesign/support.rs"]
mod support;

#[cfg(feature = "automation")]
use dilla_desktop::router::{HostSection, Route, ServerSection, UserSection};
#[cfg(feature = "automation")]
use dilla_desktop::screens::search::settings_index::Section;
use dilla_desktop::screens::search::settings_index::{self, Access};

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Every `.rs` file under `dir`.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a source directory") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The product sources (`src/`), without the generated copy table.
fn sources() -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    rust_files(&manifest().join("src"), &mut files);
    files
        .into_iter()
        .filter(|p| !p.ends_with("strings.rs"))
        .map(|p| {
            let text = std::fs::read_to_string(&p).expect("a source file");
            (p, text)
        })
        .collect()
}

// ---- tones ----

/// Where the builder that starts at byte `from` ends: the first `;` or `,` outside brackets and line comments, or the
/// bracket that closes the expression it sits in.
fn builder_end(text: &str, from: usize) -> usize {
    let mut depth = 0i32;
    let mut comment = false;
    let mut last = ' ';
    for (i, c) in text[from..].char_indices() {
        let slash = last == '/' && c == '/';
        last = c;
        if comment {
            comment = c != '\n';
            continue;
        }
        if slash {
            comment = true;
            continue;
        }
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return from + i;
                }
            }
            ';' | ',' if depth == 0 => return from + i,
            _ => {}
        }
    }
    text.len()
}

/// Task 21: the default tone is neutral, so a destructive confirm says so. Every `ConfirmDialog::new(` in the product
/// is followed by `.tone(` before its builder ends.
#[test]
fn every_confirm_dialog_passes_a_tone() {
    let mut missing = Vec::new();
    for (path, text) in sources() {
        for (at, _) in text.match_indices("ConfirmDialog::new(") {
            let args = at + "ConfirmDialog::new".len();
            // Past the call's own arguments.
            let mut depth = 0i32;
            let mut after = text.len();
            for (i, c) in text[args..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            after = args + i + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if !text[after..builder_end(&text, after)].contains(".tone(") {
                let line = text[..at].lines().count();
                missing.push(format!("{}:{line}", path.display()));
            }
        }
    }
    assert_eq!(
        missing,
        Vec::<String>::new(),
        "confirm dialogs without a tone"
    );
}

// ---- copy ----

/// Keys the redesign retired (R1): their copy was replaced by `settingsRedesign.*` or the row went. Some stay in the
/// copy tables because an older flow doc pins them; none may be read by product code again.
const RETIRED: &[&str] = &[
    // Deleted in Task 21 (no code read them, no flow doc pins them).
    "block.listEmpty",
    "block.listTitle",
    "bot.channels.empty",
    "bot.channels.title",
    "bot.health.title",
    "bot.webhooks.menu",
    "bot.webhooks.title",
    "history.optInOff",
    "history.optInOn",
    // Kept for the flow docs that pin them; superseded in the settings.
    "notify.sounds.label",
    "devices.title",
    "devices.body",
    "devices.refresh",
    "devices.signOut",
    "factorSettings.body",
    "factorSettings.nav",
    "gif.settings.title",
    "gif.settings.hint",
    "gif.settings.masked",
    "gif.settings.maskedLabel",
    "gif.settings.rating",
    "gif.settings.ratingSaved",
    "gif.settings.remove",
    "gif.settings.replace",
    "gif.settings.getKey",
    "gif.settings.loadError",
];

#[test]
fn no_code_uses_a_superseded_key() {
    let mut used = Vec::new();
    for (path, text) in sources() {
        for key in RETIRED {
            if text.contains(&format!("\"{key}\"")) {
                used.push(format!("{} reads {key}", path.display()));
            }
        }
    }
    assert_eq!(used, Vec::<String>::new());
}

// ---- anchors ----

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

/// The Channels anchors read in sentence case, as the desktop's own labels do ("New category", "Edit channel").
#[test]
fn channel_anchors_read_in_sentence_case() {
    use dilla_desktop::strings::t;
    assert_eq!(t("admin.channels.newCategory"), "New category");
    assert_eq!(t("admin.channel.open"), "Edit channel");
}

/// Design §5's anchor table: each row, found by one of its words.
#[test]
fn new_anchors_found_by_their_keywords() {
    use dilla_desktop::strings::t;
    for (query, server, label) in [
        ("join leave share camera", false, "settings.sound.voice"),
        ("ringtone", false, "settings.sound.ring"),
        ("ptt shortcut", false, "settingsRedesign.voice.pttKey"),
        ("mic test", false, "settingsRedesign.voice.micTest"),
        ("trust", false, "privacy.title"),
        ("build", false, "settingsRedesign.about.version"),
        ("upgrade", false, "settingsRedesign.about.updates"),
        ("autostart", false, "settingsRedesign.about.startAtLogin"),
        ("sync settings", false, "settingsRedesign.sync.label"),
        ("backup", false, "sync.archive"),
        ("release notes", true, "admin.releases.label"),
        ("dj", true, "settingsRedesign.music.djLabel"),
        ("greeting", true, "settingsRedesign.newMembers.message"),
        (
            "welcome channel",
            true,
            "settingsRedesign.newMembers.channel",
        ),
        ("auto role", true, "settingsRedesign.newMembers.joinRole"),
        (
            "reduced motion",
            false,
            "settingsRedesign.appearance.animations",
        ),
        ("new category", true, "admin.channels.newCategory"),
        ("edit channel", true, "admin.channel.open"),
    ] {
        let found = settings_index::search(server, query, &everything());
        assert!(
            found
                .iter()
                .any(|f| f.anchor.is_some() && f.label == t(label)),
            "{query}: {label} in {found:?}"
        );
    }
    assert!(
        settings_index::anchors().all(|(_, id, _, _)| id != "notify-sounds"),
        "the dead anchor is gone"
    );
}

/// Each anchor's label is a key of the copy, and its words are lower-case static words (never a value).
#[test]
fn every_anchor_has_a_copy_label_and_static_words() {
    let mut ids = std::collections::BTreeSet::new();
    for (section, id, label, keywords) in settings_index::anchors() {
        assert!(ids.insert(id), "{id} is one anchor");
        assert!(
            dilla_desktop::strings::try_t(label).is_some(),
            "{id}: {label} is a key"
        );
        assert!(!keywords.is_empty(), "{id} has words");
        for w in keywords {
            assert!(
                !w.is_empty()
                    && w.chars()
                        .all(|c| c.is_lowercase() || c.is_ascii_digit() || c == ' ' || c == '-'),
                "{id} ({section:?}): {w:?}"
            );
        }
    }
}

/// The fixture a section's anchors are drawn over.
#[cfg(feature = "automation")]
fn fixture_of(section: Section) -> &'static str {
    match section {
        Section::User(s) => match s {
            UserSection::Profile => "user-settings/profile-picture.json",
            UserSection::Signin => "user-settings/sign-in.json",
            UserSection::Devices => "user-settings/sync-on.json",
            UserSection::Notifications => "notify/settings.json",
            UserSection::Voice => "voice-settings/overlay-on.json",
            UserSection::Keyboard => "user-settings/keyboard.json",
            UserSection::Appearance => "user-settings/appearance.json",
            UserSection::Privacy => "user-settings/privacy-blocked.json",
            UserSection::SafetyNumbers => "trust/privacy.json",
            UserSection::About | UserSection::Diagnostics => "diagnostics/section.json",
        },
        Section::Server(s) => match s {
            ServerSection::Overview => "server-settings/overview-icon.json",
            ServerSection::Channels => "server-settings/channels.json",
            ServerSection::Emoji => "server-settings/gifs.json",
            ServerSection::Members => "server-settings/members.json",
            ServerSection::Roles => "server-settings/roles.json",
            ServerSection::Invites => "server-settings/invites.json",
            ServerSection::SelfRoles => "server-settings/self-roles.json",
            ServerSection::Bot => "server-settings/releases.json",
            ServerSection::NewMembers => "server-settings/welcome-loaded.json",
            ServerSection::Music => "bot-admin/music.json",
            ServerSection::ModerationLog => "server-settings/moderation-log.json",
            ServerSection::Bans => "server-settings/bans.json",
            ServerSection::Danger => "server-settings/danger.json",
        },
        Section::Host(HostSection::Reports) => "user-settings/host-reports.json",
    }
}

/// Anchors drawn only for another viewer (the owner's settings cannot leave the server): checked over that viewer.
#[cfg(feature = "automation")]
fn fixture_of_anchor(section: Section, id: &str) -> &'static str {
    match id {
        "danger-leave" => "server-settings/danger-b.json",
        _ => fixture_of(section),
    }
}

#[cfg(feature = "automation")]
fn settle(vcx: &mut gpui::VisualTestContext) {
    for _ in 0..6 {
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
    }
}

/// Rows drawn only over a running client (a fixture has none): each is still its anchor's reveal target in the source.
#[cfg(feature = "automation")]
const NEEDS_A_CLIENT: &[&str] = &["privacy-dm-gifs", "privacy-link-previews"];

#[cfg(feature = "automation")]
#[test]
fn rows_over_a_client_are_their_anchors_targets() {
    // Whitespace aside, so the check does not depend on how the call is wrapped.
    let all: String = sources()
        .into_iter()
        .flat_map(|(_, text)| {
            text.chars()
                .filter(|c| !c.is_whitespace())
                .collect::<Vec<_>>()
        })
        .collect();
    for id in NEEDS_A_CLIENT {
        assert!(
            all.contains(&format!("settings_reveal::anchored(\"{id}\"")),
            "{id} is drawn as its reveal target"
        );
    }
}

/// Review focus 2: every anchor of the index opens its section (the route a search result takes) and is drawn there as
/// its reveal target.
#[cfg(feature = "automation")]
#[gpui::test]
fn every_anchor_resolves_and_none_is_a_value(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::app::{AppView, Launch};
    let mut by_fixture: std::collections::BTreeMap<&str, Vec<(Section, &'static str)>> =
        std::collections::BTreeMap::new();
    for (section, id, _, _) in settings_index::anchors() {
        if NEEDS_A_CLIENT.contains(&id) {
            continue;
        }
        by_fixture
            .entry(fixture_of_anchor(section, id))
            .or_default()
            .push((section, id));
    }
    let mut missing = Vec::new();
    for (fixture, anchors) in by_fixture {
        let path = manifest().join("../parity/fixtures").join(fixture);
        let mut loaded = dilla_desktop::fixture::Fixture::load(&path, None).expect(fixture);
        // The music starts are read from a running Bot: an empty read draws their row.
        for c in loaded.state.communities.clone() {
            loaded.state.bot_admin.music_starts.insert(c.id, Vec::new());
        }
        cx.update(dilla_desktop::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (app, vcx) =
            cx.add_window_view(|window, cx| AppView::new(Launch::fixture(loaded), window, cx));
        vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(4000.0)));
        vcx.run_until_parked();
        for (section, id) in anchors {
            let route = match section {
                Section::User(s) => Route::Settings(Some(s)),
                Section::Host(s) => Route::HostSettings(s),
                Section::Server(s) => {
                    let community = app
                        .read_with(vcx, |a, _| a.server_settings())
                        .map(|(v, _)| v.read_with(vcx, |v, _| v.community()))
                        .unwrap_or_else(|| panic!("{fixture}: a server's settings"));
                    Route::ServerSettings {
                        community,
                        section: Some(s),
                    }
                }
            };
            app.update_in(vcx, |a, window, cx| {
                a.open_route_at(&route, Some(id), window, cx)
            });
            settle(vcx);
            // Push to talk's own rows show in that mode: the person picks it first.
            // The overlay's corner shows while the overlay is on.
            if id == "voice-corner" {
                support::click_node(
                    vcx,
                    "Switch",
                    dilla_desktop::strings::t("signalSettings.voice.overlayShow"),
                );
                settle(vcx);
            }
            if matches!(id, "voice-ptt-key" | "voice-release") {
                support::click_node(
                    vcx,
                    "RadioButton",
                    dilla_desktop::strings::t("settings.voice.ptt"),
                );
                settle(vcx);
            }
            let selector: &'static str =
                Box::leak(format!("settings-anchor-{id}").into_boxed_str());
            if vcx.debug_bounds(selector).is_none() {
                missing.push(format!("{id} ({section:?}, over {fixture})"));
            }
        }
    }
    assert_eq!(
        missing,
        Vec::<String>::new(),
        "anchors not drawn in their section"
    );
}
