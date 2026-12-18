//! The settings the palette finds (`packages/web/src/settings/registry.ts`: `SETTINGS_REGISTRY` and `searchSettings`):
//! static metadata only, so a search never indexes a value of the configuration, the account or a member. Each entry names
//! its section, its group and the words that find it; a section may carry anchors (rows inside it).

use dilla_client::state::{AppState, CommunityId};

use crate::router::{ServerSection, UserSection};
use crate::strings::t;

/// Which section a result opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    User(UserSection),
    Server(ServerSection),
}

/// What the viewer may do in a server (`SettingsAccess`): the advisory gate on which server sections are listed. The
/// instance checks every operation itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Access {
    pub loaded: bool,
    pub manage_community: bool,
    pub manage_channels: bool,
    pub manage_roles: bool,
    pub create_invite: bool,
    pub ban_members: bool,
    pub view_audit_log: bool,
}

impl Access {
    /// The viewer's access in `community` (Shell.tsx: the server results are listed only once `access.loaded`): the one
    /// access slice as the server settings read it (`server_admin::access_in`), which the shell reads when a community is
    /// selected. Until that read lands nothing is loaded, so no server section is listed; there is no owner stand-in.
    pub fn of(state: &AppState, community: CommunityId) -> Self {
        let a = dilla_client::state::server_admin::access_in(state, community);
        Self {
            loaded: a.loaded,
            manage_community: a.manage_community,
            manage_channels: a.manage_channels,
            manage_roles: a.manage_roles,
            create_invite: a.create_invite,
            ban_members: a.ban_members,
            view_audit_log: a.view_audit_log,
        }
    }
}

/// `SettingsAccess` keys a server section may need.
#[derive(Clone, Copy)]
enum Need {
    Member,
    ManageCommunity,
    ManageChannels,
    ManageRoles,
    CreateInvite,
    BanMembers,
    ViewAuditLog,
}

impl Need {
    fn met(self, a: &Access) -> bool {
        a.loaded
            && match self {
                Self::Member => true,
                Self::ManageCommunity => a.manage_community,
                Self::ManageChannels => a.manage_channels,
                Self::ManageRoles => a.manage_roles,
                Self::CreateInvite => a.create_invite,
                Self::BanMembers => a.ban_members,
                Self::ViewAuditLog => a.view_audit_log,
            }
    }
}

/// A row inside a section: its label key and the words that find it.
struct Anchor {
    id: &'static str,
    label: &'static str,
    keywords: &'static [&'static str],
}

struct Entry {
    section: Section,
    /// `workspace.group.*`.
    group: &'static str,
    /// `workspace.<id>`.
    label: &'static str,
    keywords: &'static [&'static str],
    need: Need,
    anchors: &'static [Anchor],
}

const fn anchor(
    id: &'static str,
    label: &'static str,
    keywords: &'static [&'static str],
) -> Anchor {
    Anchor {
        id,
        label,
        keywords,
    }
}

const fn user(
    id: UserSection,
    label: &'static str,
    keywords: &'static [&'static str],
    anchors: &'static [Anchor],
) -> Entry {
    Entry {
        section: Section::User(id),
        group: "workspace.group.you",
        label,
        keywords,
        need: Need::Member,
        anchors,
    }
}

const fn server(
    id: ServerSection,
    group: &'static str,
    label: &'static str,
    need: Need,
    keywords: &'static [&'static str],
    anchors: &'static [Anchor],
) -> Entry {
    Entry {
        section: Section::Server(id),
        group,
        label,
        keywords,
        need,
        anchors,
    }
}

/// `SETTINGS_REGISTRY`, in its order.
static REGISTRY: &[Entry] = &[
    user(
        UserSection::Profile,
        "workspace.profile",
        &["account", "identity"],
        &[
            anchor(
                "profile-display",
                "profile.display.label",
                &["name", "nickname"],
            ),
            anchor(
                "profile-status",
                "profile.status.label",
                &["presence", "message"],
            ),
            anchor("profile-bio", "profile.bio.label", &["biography", "about"]),
        ],
    ),
    user(
        UserSection::Signin,
        "workspace.signin",
        &[
            "password",
            "authentication",
            "totp",
            "passkey",
            "recovery",
            "security",
            "two factor",
        ],
        &[
            anchor(
                "signin-password",
                "factorSettings.password",
                &["change", "password"],
            ),
            anchor(
                "signin-totp",
                "factorSettings.totp",
                &["authenticator", "two factor"],
            ),
            anchor(
                "signin-passkeys",
                "factorSettings.passkeys",
                &["security key", "webauthn"],
            ),
            anchor(
                "signin-codes",
                "factorSettings.codes",
                &["backup", "recovery"],
            ),
        ],
    ),
    // Devices & sync (the settings redesign): the words of Devices and of Sync, the section it took in.
    user(
        UserSection::Devices,
        "settingsRedesign.nav.devicesSync",
        &[
            "rename",
            "revoke",
            "recovery key",
            "sign out",
            "forget",
            "sessions",
            "sync",
            "other devices",
            "read positions",
            "blocks",
            "verifications",
            "turn on",
        ],
        &[],
    ),
    user(
        UserSection::Notifications,
        "workspace.notifications",
        &[
            "sound",
            "mute",
            "browser",
            "permission",
            "mentions",
            "channel",
            "server",
        ],
        &[
            anchor(
                "notify-server",
                "notify.server.hint",
                &["server", "mentions", "default"],
            ),
            anchor(
                "notify-everyone",
                "notify.everyone.label",
                &["everyone", "here"],
            ),
            anchor(
                "notify-desktop",
                "notify.desktop.label",
                &["browser", "permission", "desktop"],
            ),
            anchor(
                "notify-sounds",
                "notify.sounds.label",
                &["join", "leave", "ring", "sound"],
            ),
        ],
    ),
    user(
        UserSection::Voice,
        "workspace.voice",
        &[
            "microphone",
            "input",
            "output",
            "speaker",
            "permission",
            "push to talk",
            "ptt",
            "noise",
            "test",
        ],
        &[anchor(
            "voice-test",
            "signalSettings.voice.testStart",
            &[
                "microphone",
                "input",
                "test",
                "sensitivity",
                "threshold",
                "volume",
            ],
        )],
    ),
    user(
        UserSection::Keyboard,
        "workspace.keyboard",
        &["shortcut", "binding", "keys", "push to talk"],
        &[],
    ),
    user(
        UserSection::Appearance,
        "workspace.appearance",
        &["theme", "dark", "light", "contrast", "density", "motion"],
        &[
            anchor(
                "appearance-theme",
                "appearance.theme.label",
                &["dark", "light", "system", "contrast"],
            ),
            anchor(
                "appearance-density",
                "workspace.density",
                &["compact", "regular"],
            ),
            anchor(
                "appearance-motion",
                "workspace.motion",
                &["animation", "accessibility"],
            ),
        ],
    ),
    user(
        UserSection::Privacy,
        "workspace.privacy",
        &[
            "contact",
            "verification",
            "safety number",
            "changed key",
            "compare",
        ],
        &[],
    ),
    // The settings redesign's own sections (their rows' anchors come with their content).
    user(
        UserSection::SafetyNumbers,
        "settingsRedesign.nav.safetyNumbers",
        &["verify", "verification", "compare", "contacts", "people"],
        &[],
    ),
    user(
        UserSection::About,
        "settingsRedesign.nav.about",
        &["version", "update", "updates", "start at login", "release"],
        &[],
    ),
    user(
        UserSection::Diagnostics,
        "workspace.diagnostics",
        &["connection", "instance", "device", "error", "copy", "debug"],
        &[],
    ),
    server(
        ServerSection::Overview,
        "workspace.group.server",
        "workspace.overview",
        Need::ManageCommunity,
        &["name", "afk", "timeout", "idle"],
        &[],
    ),
    server(
        ServerSection::Channels,
        "workspace.group.server",
        "workspace.channels",
        Need::ManageChannels,
        &["category", "text", "voice", "order", "permissions"],
        &[],
    ),
    // Emoji & GIFs (the settings redesign): the words of Emoji and of GIFs, the section it took in.
    server(
        ServerSection::Emoji,
        "workspace.group.server",
        "settingsRedesign.nav.emojiGifs",
        Need::ManageCommunity,
        &[
            "emoji", "custom", "reaction", "upload", "animated", "gifs", "giphy", "provider",
            "key", "rating",
        ],
        &[],
    ),
    server(
        ServerSection::Members,
        "workspace.group.people",
        "workspace.members",
        Need::Member,
        &["people", "role", "kick", "ban", "timeout", "warn"],
        &[],
    ),
    server(
        ServerSection::Roles,
        "workspace.group.people",
        "workspace.roles",
        Need::ManageRoles,
        &["create", "edit", "order", "permissions"],
        &[],
    ),
    server(
        ServerSection::Invites,
        "workspace.group.people",
        "workspace.invites",
        Need::CreateInvite,
        &["invitation", "join", "link"],
        &[],
    ),
    server(
        ServerSection::SelfRoles,
        "workspace.group.people",
        "workspace.selfRoles",
        Need::Member,
        &["self service", "personal roles", "role panel", "publish"],
        &[],
    ),
    server(
        ServerSection::Bot,
        "workspace.group.automation",
        "workspace.bot",
        Need::ManageCommunity,
        &[
            "installation",
            "enable",
            "disable",
            "display name",
            "capabilities",
        ],
        &[],
    ),
    // New members (the settings redesign): the words of Welcome messages and of Join roles, the sections it took in. It
    // is Manage server's; its join-role group's own need (Manage roles too) comes with the group's anchor.
    server(
        ServerSection::NewMembers,
        "workspace.group.automation",
        "settingsRedesign.nav.newMembers",
        Need::ManageCommunity,
        &[
            "welcome",
            "greeting",
            "destination",
            "preview",
            "join message",
            "automatic",
            "new member",
            "join role",
        ],
        &[],
    ),
    server(
        ServerSection::Music,
        "workspace.group.automation",
        "workspace.music",
        Need::ManageCommunity,
        &["dj roles", "youtube", "provider", "playback"],
        &[anchor(
            "music-providers",
            "workspace.providers.title",
            &["youtube", "playback"],
        )],
    ),
    server(
        ServerSection::ModerationLog,
        "workspace.group.moderation",
        "workspace.moderationLog",
        Need::ViewAuditLog,
        &["audit", "cases", "evidence", "manual"],
        &[],
    ),
    server(
        ServerSection::Bans,
        "workspace.group.moderation",
        "workspace.bans",
        Need::BanMembers,
        &["unban", "banned"],
        &[],
    ),
    server(
        ServerSection::Danger,
        "workspace.group.actions",
        "workspace.danger",
        Need::Member,
        &["ownership", "transfer", "delete", "leave"],
        &[],
    ),
];

/// One setting the palette lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub section: Section,
    /// The section's or the anchor's label.
    pub label: String,
    /// `{group} / {section}`.
    pub breadcrumb: String,
    /// The anchor's id; `None` for the section itself.
    pub anchor: Option<&'static str>,
}

/// The sections of `scope` the viewer is shown (`availableSettings`): the user's own, or the server's the access allows.
fn available(server_scope: bool, access: &Access) -> impl Iterator<Item = &'static Entry> + '_ {
    REGISTRY.iter().filter(move |e| match e.section {
        Section::User(_) => !server_scope,
        Section::Server(_) => server_scope && e.need.met(access),
    })
}

/// `searchSettings`: the sections and rows whose words (label, description, breadcrumb, keywords) hold every term of
/// `query` at a word's start (never inside a word: "sto" is not in "custom"), best first: an exact label, then one that starts with the query, then the rest, each in registry order.
pub fn search(server_scope: bool, query: &str, access: &Access) -> Vec<Found> {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return Vec::new();
    }
    let terms: Vec<&str> = normalized.split_whitespace().collect();
    let mut found: Vec<(u8, Found)> = Vec::new();
    for entry in available(server_scope, access) {
        let breadcrumb = format!("{} / {}", t(entry.group), t(entry.label));
        let own = std::iter::once((None, entry.label, entry.keywords)).chain(
            entry
                .anchors
                .iter()
                .map(|a| (Some(a.id), a.label, a.keywords)),
        );
        for (anchor, label_key, keywords) in own {
            let label = t(label_key);
            let lower = label.to_lowercase();
            let haystack = format!("{label} {breadcrumb} {}", keywords.join(" ")).to_lowercase();
            if !terms.iter().all(|term| at_word_start(&haystack, term)) {
                continue;
            }
            let rank = if lower == normalized {
                0
            } else if lower.starts_with(&normalized) {
                1
            } else {
                2
            };
            found.push((
                rank,
                Found {
                    section: entry.section,
                    label: label.to_owned(),
                    breadcrumb: breadcrumb.clone(),
                    anchor,
                },
            ));
        }
    }
    // A stable sort keeps registry order within a rank, as the web's sort does.
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, f)| f).collect()
}

/// Whether `term` starts at a word of `haystack`: its start, or after a character that is not a letter or a digit.
fn at_word_start(haystack: &str, term: &str) -> bool {
    haystack.match_indices(term).any(|(i, _)| {
        haystack[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::try_t;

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

    #[test]
    fn every_key_the_registry_names_is_in_the_copy() {
        for entry in REGISTRY {
            assert!(try_t(entry.group).is_some(), "{}", entry.group);
            assert!(try_t(entry.label).is_some(), "{}", entry.label);
            for a in entry.anchors {
                assert!(try_t(a.label).is_some(), "{}", a.label);
            }
        }
    }

    /// e2e/web/search-settings.spec.ts: "microphone test" finds the Voice section ("You / Voice") first.
    #[test]
    fn microphone_test_finds_the_voice_section() {
        let found = search(false, "microphone test", &Access::default());
        assert_eq!(found[0].breadcrumb, "You / Voice");
        assert_eq!(found[0].section, Section::User(UserSection::Voice));
        // The "test" row inside it, by anchor, follows or leads; every result is in Voice.
        assert!(
            found
                .iter()
                .all(|f| f.section == Section::User(UserSection::Voice))
        );
    }

    /// Part C wave 2: "sync" finds Sync first, as does what it keeps the same everywhere; since the settings redesign Sync
    /// is part of Devices & sync ("You / Devices & sync").
    #[test]
    fn sync_finds_the_sync_section() {
        let found = search(false, "sync", &Access::default());
        assert_eq!(found[0].breadcrumb, "You / Devices & sync");
        assert_eq!(found[0].section, Section::User(UserSection::Devices));
        let found = search(false, "read positions", &Access::default());
        assert_eq!(found[0].section, Section::User(UserSection::Devices));
    }

    /// The settings redesign: the merged sections are found by the words of the sections they took in, under the access
    /// the section needs.
    #[test]
    fn merged_sections_keep_their_words() {
        let gifs = search(true, "giphy", &everything());
        assert_eq!(gifs[0].section, Section::Server(ServerSection::Emoji));
        let join = search(true, "join role", &everything());
        assert_eq!(join[0].section, Section::Server(ServerSection::NewMembers));
        let member = Access {
            loaded: true,
            ..Access::default()
        };
        assert!(search(true, "giphy", &member).is_empty());
        assert!(search(true, "greeting", &member).is_empty());
    }

    #[test]
    fn an_empty_query_finds_nothing_and_a_label_beats_a_keyword() {
        assert!(search(false, "   ", &Access::default()).is_empty());
        let found = search(false, "voice", &Access::default());
        assert_eq!(found[0].label, "Voice");
        assert_eq!(found[0].anchor, None);
    }

    /// A term matches where a word starts, never inside one: "sto" does not find Emoji through its keyword "custom", and
    /// "cust" does.
    #[test]
    fn a_term_matches_at_a_word_start_only() {
        let emoji = |q: &str| {
            search(true, q, &everything())
                .iter()
                .any(|f| f.section == Section::Server(ServerSection::Emoji) && f.anchor.is_none())
        };
        assert!(!emoji("sto"), "\"sto\" is inside \"custom\"");
        assert!(emoji("cust"), "\"cust\" starts \"custom\"");
        assert!(emoji("emo"));
    }

    #[test]
    fn server_sections_follow_the_access() {
        let none = Access {
            loaded: true,
            ..Access::default()
        };
        let sections = |a: &Access| -> Vec<_> {
            // Members and Roles are both under People (a term matches at a word's start, so "a" no longer finds all).
            search(true, "people", a)
                .into_iter()
                .map(|f| f.section)
                .collect::<Vec<_>>()
        };
        assert!(!sections(&Access::default()).iter().any(|_| true));
        let member = sections(&none);
        assert!(member.contains(&Section::Server(ServerSection::Members)));
        assert!(!member.contains(&Section::Server(ServerSection::Roles)));
        assert!(sections(&everything()).contains(&Section::Server(ServerSection::Roles)));
    }

    /// Shell.tsx: the server results follow the viewer's real access, so a member who may ban (and is not the owner)
    /// finds the Bans section; before the access is read, no server section is listed.
    #[test]
    fn a_member_with_ban_rights_finds_the_bans_section() {
        use dilla_client::state::roles::CommunityAccess;
        use dilla_client::state::{Community, UserId};

        let c = CommunityId([7; 16]);
        let mut state = AppState::default();
        state.account.user_id = Some(UserId([2; 16]));
        state.communities.push(Community {
            id: c,
            name: "Midgard Crew".to_owned(),
            owner: UserId([1; 16]),
            policy_version: 0,
        });
        let bans = |state: &AppState| {
            search(true, "bans", &Access::of(state, c))
                .into_iter()
                .any(|f| f.section == Section::Server(ServerSection::Bans))
        };
        assert!(!bans(&state));
        state.roles.access.insert(
            c,
            CommunityAccess {
                loaded: true,
                ban_members: true,
                ..CommunityAccess::default()
            },
        );
        assert!(bans(&state));
    }
}
