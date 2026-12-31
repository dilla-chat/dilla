//! The settings the palette and the settings frame find (`packages/web/src/settings/registry.ts`: `SETTINGS_REGISTRY` and
//! `searchSettings`): static metadata only, so a search never indexes a value of the configuration, the account or a
//! member (review focus 2: this file reads no app state, preference or client). Each entry names its section, its group
//! and the words that find it; a section may carry anchors (rows inside it).

use crate::router::{HostSection, ServerSection, UserSection};
use crate::strings::{t, tf};

/// Which section a result opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    User(UserSection),
    Server(ServerSection),
    /// Of the settings' Host side: found only by the people who run the host.
    Host(HostSection),
}

/// What the viewer may do in a server (`SettingsAccess`): the advisory gate on which server sections are listed. The
/// instance checks every operation itself. The app reads it from its state (`search::settings_access`); this index never
/// does.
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
                "profile-picture",
                "avatar.row.label",
                &["avatar", "photo", "image", "picture"],
            ),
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
        &[
            anchor(
                "devices-this",
                "settingsRedesign.devices.group.this",
                &["sign out", "log out", "rename", "device"],
            ),
            anchor("sync", "settingsRedesign.sync.label", &["sync", "settings"]),
            anchor(
                "sync-archive",
                "sync.archive",
                &["backup", "history", "restore"],
            ),
        ],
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
        ],
    ),
    user(
        UserSection::Voice,
        "settingsRedesign.nav.voiceAudio",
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
        &[
            anchor(
                "voice-test",
                "settingsRedesign.voice.micTest",
                &["mic", "test", "check", "level", "sensitivity", "microphone"],
            ),
            anchor(
                "voice-ptt-key",
                "settingsRedesign.voice.pttKey",
                &["ptt", "shortcut", "key"],
            ),
            anchor(
                "voice-release",
                "signalSettings.voice.release",
                &["ptt", "delay"],
            ),
            anchor(
                "voice-corner",
                "signalSettings.voice.overlayCornerLabel",
                &["overlay", "position"],
            ),
            anchor(
                "voice-input",
                "settings.voice.input",
                &["microphone", "input"],
            ),
            anchor(
                "voice-input-volume",
                "settingsRedesign.voice.inputVolume",
                &["microphone", "volume", "gain"],
            ),
            anchor(
                "voice-output",
                "settings.voice.output",
                &["speaker", "headphones", "output"],
            ),
            anchor(
                "voice-output-volume",
                "settingsRedesign.voice.outputVolume",
                &["speaker", "volume"],
            ),
            anchor(
                "voice-app-sounds-volume",
                "settingsRedesign.voice.appSoundsVolume",
                &["sounds", "volume", "ring", "cues"],
            ),
            anchor(
                "voice-auto",
                "signalSettings.voice.auto",
                &["sensitivity", "threshold", "gate"],
            ),
            anchor(
                "voice-mode",
                "signalSettings.voice.inputMode",
                &["voice activity", "push to talk", "ptt"],
            ),
            anchor("voice-noise", "settings.voice.noise", &["noise", "rnnoise"]),
            anchor(
                "voice-echo",
                "signalSettings.voice.echo",
                &["echo", "feedback"],
            ),
            anchor("voice-agc", "signalSettings.voice.agc", &["gain", "agc"]),
            anchor(
                "voice-call-sounds",
                "settings.sound.voice",
                &["join", "leave", "share", "camera", "sound"],
            ),
            anchor(
                "voice-ring",
                "settings.sound.ring",
                &["ring", "ringtone", "incoming"],
            ),
            anchor(
                "voice-seasonal-sounds",
                "seasonal.row.label",
                &[
                    "holiday",
                    "seasonal",
                    "christmas",
                    "easter",
                    "halloween",
                    "sound",
                ],
            ),
            anchor(
                "voice-seasonal-effects",
                "effects.row.label",
                &[
                    "holiday",
                    "seasonal",
                    "snow",
                    "winter",
                    "effects",
                    "animation",
                ],
            ),
            anchor(
                "voice-overlay",
                "signalSettings.voice.overlayShow",
                &["overlay", "game"],
            ),
        ],
    ),
    user(
        UserSection::Keyboard,
        "workspace.keyboard",
        &["shortcut", "binding", "keys", "push to talk"],
        &[
            anchor(
                "keyboard-search",
                "settingsRedesign.keyboard.openSearch",
                &["shortcut", "key"],
            ),
            anchor(
                "keyboard-mute",
                "signalSettings.keyboard.mute",
                &["shortcut", "key"],
            ),
            anchor(
                "keyboard-deafen",
                "signalSettings.keyboard.deafen",
                &["shortcut", "key"],
            ),
            anchor("keyboard-ptt", "signalSettings.keyboard.ptt", &["ptt"]),
            anchor(
                "keyboard-close",
                "signalSettings.keyboard.close",
                &["shortcut", "key"],
            ),
            anchor(
                "keyboard-jump",
                "signalSettings.keyboard.jump",
                &["shortcut", "key"],
            ),
            anchor(
                "keyboard-search-slash",
                "settingsRedesign.keyboard.openSearchAlt",
                &["shortcut", "key"],
            ),
            anchor(
                "keyboard-search-channel",
                "keyboard.searchChannelAction",
                &["shortcut", "key"],
            ),
            anchor(
                "keyboard-open-settings",
                "settingsRedesign.keyboard.openSettings",
                &["shortcut", "key", "preferences"],
            ),
            anchor(
                "keyboard-dm-call",
                "keyboard.dmCallAction",
                &["shortcut", "key"],
            ),
            anchor(
                "keyboard-members",
                "signalSettings.keyboard.members",
                &["shortcut", "key", "people"],
            ),
            anchor(
                "keyboard-threads",
                "signalSettings.keyboard.threads",
                &["shortcut", "key", "call chat"],
            ),
            anchor(
                "keyboard-jump-unread",
                "keyboard.jumpUnreadAction",
                &["shortcut", "key"],
            ),
            anchor(
                "keyboard-global",
                "signalSettings.keyboard.global",
                &["global", "system-wide"],
            ),
        ],
    ),
    user(
        UserSection::Appearance,
        "workspace.appearance",
        &["density", "motion"],
        &[
            anchor(
                "appearance-density",
                "workspace.density",
                &["compact", "regular"],
            ),
            anchor(
                "appearance-motion",
                "settingsRedesign.appearance.animations",
                &[
                    "reduced",
                    "motion",
                    "animation",
                    "animations",
                    "accessibility",
                ],
            ),
        ],
    ),
    user(
        UserSection::Privacy,
        "workspace.privacy",
        // What leaves this device and who is blocked (settings redesign Task 12); the contacts are Safety numbers'.
        &["gif", "link preview", "blocked", "unblock"],
        &[
            anchor("privacy-dm-gifs", "gif.dm.title", &["gif", "giphy"]),
            anchor(
                "privacy-link-previews",
                "previews.setting",
                &["link", "preview", "url"],
            ),
            anchor(
                "privacy-blocked",
                "settingsRedesign.privacy.group.blocked",
                &["block", "unblock"],
            ),
        ],
    ),
    // The settings redesign's own sections (their rows' anchors come with their content).
    user(
        UserSection::SafetyNumbers,
        "settingsRedesign.nav.safetyNumbers",
        &[
            "safety number",
            "changed key",
            "compare",
            "verification",
            "contact",
            "verify contact trust key",
            "verify",
            "contacts",
            "people",
        ],
        &[anchor(
            "safety-compare",
            "privacy.title",
            &["verify", "contact", "trust", "key"],
        )],
    ),
    user(
        UserSection::About,
        "settingsRedesign.nav.about",
        &["version", "update", "updates", "start at login", "release"],
        &[
            anchor(
                "about-version",
                "settingsRedesign.about.version",
                &["version", "build", "about"],
            ),
            anchor(
                "about-updates",
                "settingsRedesign.about.updates",
                &["update", "upgrade", "release"],
            ),
            anchor(
                "about-startup",
                "settingsRedesign.about.startAtLogin",
                &["autostart", "startup", "login", "boot"],
            ),
        ],
    ),
    user(
        UserSection::Diagnostics,
        "workspace.diagnostics",
        &["connection", "instance", "device", "error", "copy", "debug"],
        &[
            anchor(
                "diag-connection",
                "diagnostics.connection",
                &["diagnostics"],
            ),
            anchor("diag-instance", "diagnostics.instance", &["diagnostics"]),
            anchor(
                "diag-devices",
                "settingsRedesign.diag.devices",
                &["diagnostics"],
            ),
            anchor(
                "diag-key-packages",
                "diagnostics.keyPackages",
                &["diagnostics"],
            ),
            anchor(
                "diag-generation",
                "diagnostics.generation",
                &["diagnostics"],
            ),
        ],
    ),
    server(
        ServerSection::Overview,
        "workspace.group.server",
        "workspace.overview",
        Need::ManageCommunity,
        &["name", "afk", "timeout", "idle"],
        &[
            anchor("overview-icon", "avatar.icon.label", &["icon", "picture"]),
            anchor("overview-name", "admin.overview.name", &["rename"]),
            anchor("overview-afk", "admin.overview.afk", &["afk", "idle"]),
        ],
    ),
    server(
        ServerSection::Channels,
        "workspace.group.server",
        "workspace.channels",
        Need::ManageChannels,
        &["category", "text", "voice", "order", "permissions"],
        &[
            anchor(
                "channels-new-category",
                "admin.channels.newCategory",
                &["category", "channel", "create"],
            ),
            anchor(
                "channels-edit",
                "admin.channel.open",
                &[
                    "channel",
                    "topic",
                    "slow mode",
                    "history",
                    "access",
                    "private",
                    "permissions",
                ],
            ),
        ],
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
        &[
            anchor("emoji-add", "emoji.add", &["emoji", "custom", "upload"]),
            anchor(
                "gifs",
                "settingsRedesign.emojiGifs.giphyKey",
                &["gif", "giphy", "api", "key"],
            ),
            anchor(
                "gifs-rating",
                "settingsRedesign.emojiGifs.rating",
                &["gif", "rating"],
            ),
        ],
    ),
    server(
        ServerSection::Members,
        "workspace.group.people",
        "workspace.members",
        Need::Member,
        &["people", "role", "kick", "ban", "timeout", "warn"],
        &[anchor(
            "members-list",
            "workspace.members",
            &[
                "member", "people", "kick", "ban", "warn", "timeout", "roles",
            ],
        )],
    ),
    server(
        ServerSection::Roles,
        "workspace.group.people",
        "workspace.roles",
        Need::ManageRoles,
        &["create", "edit", "order", "permissions"],
        &[
            anchor(
                "role-perm-music",
                "perm.music",
                &["permission", "role", "dj"],
            ),
            anchor("role-name", "roles.editor.name", &["role", "name"]),
            anchor(
                "role-colour",
                "roles.editor.color",
                &["role", "colour", "color"],
            ),
        ],
    ),
    server(
        ServerSection::Invites,
        "workspace.group.people",
        "workspace.invites",
        Need::CreateInvite,
        &["invitation", "join", "link"],
        &[
            anchor(
                "invites-expiry",
                "serverSettings.invites.expires",
                &["invite", "expiry"],
            ),
            anchor(
                "invites-uses",
                "serverSettings.invites.uses",
                &["invite", "uses"],
            ),
        ],
    ),
    server(
        ServerSection::SelfRoles,
        "workspace.group.people",
        "workspace.selfRoles",
        Need::Member,
        &["self service", "personal roles", "role panel", "publish"],
        &[anchor(
            "self-roles-channel",
            "settingsRedesign.selfRoles.channel",
            &["role", "panel", "publish"],
        )],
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
        &[
            anchor(
                "bot-cap-music",
                "serverSettings.bot.cap.music",
                &["bot", "capability"],
            ),
            anchor(
                "bot-cap-polls",
                "serverSettings.bot.cap.polls",
                &["bot", "capability"],
            ),
            anchor(
                "bot-cap-reminders",
                "serverSettings.bot.cap.reminders",
                &["bot", "capability"],
            ),
            anchor(
                "bot-cap-welcome",
                "serverSettings.bot.cap.welcome",
                &["bot", "capability"],
            ),
            anchor(
                "bot-cap-roles",
                "serverSettings.bot.cap.roles",
                &["bot", "capability"],
            ),
            anchor(
                "bot-cap-announcements",
                "serverSettings.bot.cap.announcements",
                &["bot", "capability"],
            ),
            anchor(
                "bot-cap-warnings",
                "serverSettings.bot.cap.warnings",
                &["bot", "capability"],
            ),
            anchor(
                "bot-cap-removal",
                "serverSettings.bot.cap.removal",
                &["bot", "capability"],
            ),
            anchor(
                "bot-cap-kick",
                "serverSettings.bot.cap.kick",
                &["bot", "capability"],
            ),
            anchor(
                "bot-cap-ban",
                "serverSettings.bot.cap.ban",
                &["bot", "capability"],
            ),
            anchor("bot-health", "bot.health.ok", &["bot", "health", "status"]),
            anchor("bot-voice", "serverSettings.bot.voice", &["bot", "voice"]),
            anchor(
                "releases",
                "admin.releases.label",
                &["releases", "release notes", "channel"],
            ),
            anchor(
                "bot-webhooks",
                "settingsRedesign.bot.group.webhooks",
                &["webhook", "address"],
            ),
        ],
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
        &[
            anchor(
                "welcome-channel",
                "settingsRedesign.newMembers.channel",
                &["welcome", "channel"],
            ),
            anchor(
                "welcome-message",
                "settingsRedesign.newMembers.message",
                &["welcome", "message", "greeting"],
            ),
            anchor(
                "join-role",
                "settingsRedesign.newMembers.joinRole",
                &["join role", "auto role"],
            ),
        ],
    ),
    server(
        ServerSection::Music,
        "workspace.group.automation",
        "workspace.music",
        Need::ManageCommunity,
        &["dj roles", "youtube", "provider", "playback"],
        &[
            anchor(
                "music-dj",
                "settingsRedesign.music.djLabel",
                &["dj", "music", "control"],
            ),
            anchor(
                "music-volume",
                "serverSettings.music.volume",
                &["music", "volume"],
            ),
            anchor(
                "music-idle",
                "serverSettings.music.idle",
                &["music", "idle", "leave"],
            ),
            anchor(
                "music-providers",
                "workspace.providers.title",
                &["youtube", "provider", "playback"],
            ),
            anchor("music-starts", "bot.music.timings", &["music", "timings"]),
        ],
    ),
    server(
        ServerSection::ModerationLog,
        "workspace.group.moderation",
        "workspace.moderationLog",
        Need::ViewAuditLog,
        &["audit", "cases", "evidence", "manual"],
        &[anchor(
            "moderation-log",
            "workspace.moderationLog",
            &["audit", "log", "cases", "warnings", "voice"],
        )],
    ),
    server(
        ServerSection::Bans,
        "workspace.group.moderation",
        "workspace.bans",
        Need::BanMembers,
        &["unban", "banned"],
        &[anchor(
            "bans-list",
            "settingsRedesign.bans.unban",
            &["ban", "unban", "banned"],
        )],
    ),
    server(
        ServerSection::Danger,
        "workspace.group.actions",
        "workspace.danger",
        Need::Member,
        &["ownership", "transfer", "delete", "leave"],
        &[
            anchor(
                "danger-hand-over",
                "settingsRedesign.danger.handOver",
                &["transfer", "owner"],
            ),
            anchor(
                "danger-delete",
                "settingsRedesign.danger.delete",
                &["delete", "remove", "server"],
            ),
            anchor("danger-leave", "settingsRedesign.nav.leave", &["leave"]),
        ],
    ),
    Entry {
        section: Section::Host(HostSection::Reports),
        group: "settingsRedesign.nav.group.host",
        label: "settingsRedesign.nav.reports",
        keywords: &["reported", "queue", "moderation"],
        need: Need::Member,
        anchors: &[],
    },
];

/// Every row anchor the index holds: its section, id, label key and words (tests check each one is drawn in its section,
/// under a label from the copy, with static words).
pub fn anchors()
-> impl Iterator<Item = (Section, &'static str, &'static str, &'static [&'static str])> {
    REGISTRY.iter().flat_map(|e| {
        e.anchors
            .iter()
            .map(|a| (e.section, a.id, a.label, a.keywords))
    })
}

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
        Section::Host(_) => false,
    })
}

/// The most results the settings frame lists (design §8).
pub const FRAME_CAP: usize = 12;

/// A result's breadcrumb in the settings frame (design §8): "You / {section}", "{server} / {section}" for a
/// server's, "Host / {section}" for the host's.
/// `server` is the open server's name; it is shown, never searched.
pub fn crumb(section: Section, server: Option<&str>) -> String {
    let label = REGISTRY
        .iter()
        .find(|e| e.section == section)
        .map_or("", |e| t(e.label));
    match (section, server) {
        (Section::Server(_), Some(server)) => tf(
            "settingsRedesign.search.crumb.server",
            &[("server", server), ("section", label)],
        ),
        (Section::Host(_), _) => tf("settingsRedesign.search.crumb.host", &[("section", label)]),
        _ => tf("settingsRedesign.search.crumb.you", &[("section", label)]),
    }
}

/// The query's terms, lower case; `None` for an empty query.
fn terms_of(query: &str) -> Option<(String, Vec<String>)> {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return None;
    }
    let terms = normalized.split_whitespace().map(str::to_owned).collect();
    Some((normalized, terms))
}

/// The rank of each of `entries`' sections and rows that hold every term at a word's start (0 an exact label, 1 a label
/// that starts with the query, 2 the rest), in registry order. The words are static (labels, the group, keywords): never
/// a name or a value, so the breadcrumb `crumb_of` gives is shown, not searched.
fn matches<'a>(
    entries: impl Iterator<Item = &'a Entry>,
    normalized: &str,
    terms: &[String],
    crumb_of: impl Fn(&Entry) -> String,
) -> Vec<(u8, Found)> {
    let mut found = Vec::new();
    for entry in entries {
        let words = format!("{} / {}", t(entry.group), t(entry.label));
        let breadcrumb = crumb_of(entry);
        let own = std::iter::once((None, entry.label, entry.keywords)).chain(
            entry
                .anchors
                .iter()
                .map(|a| (Some(a.id), a.label, a.keywords)),
        );
        for (anchor, label_key, keywords) in own {
            let label = t(label_key);
            let lower = label.to_lowercase();
            // A row's own words (its label and keywords) find it; the breadcrumb's only complete a query, and the section
            // entry stands for the rows a term reaches through the breadcrumb alone (Task 21 review).
            let own = format!("{label} {}", keywords.join(" ")).to_lowercase();
            let all = format!("{label} {words} {}", keywords.join(" ")).to_lowercase();
            if !terms.iter().all(|term| at_word_start(&all, term)) {
                continue;
            }
            let own_hits = terms
                .iter()
                .filter(|term| at_word_start(&own, term))
                .count();
            if anchor.is_some() && own_hits == 0 {
                continue;
            }
            let rank = if lower == normalized {
                0
            } else if lower.starts_with(normalized) {
                1
            } else if own_hits == terms.len() {
                2
            } else {
                3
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
    found
}

/// `searchSettings`: the sections and rows whose words (label, description, breadcrumb, keywords) hold every term of
/// `query` at a word's start (never inside a word: "sto" is not in "custom"), best first: an exact label, then one that
/// starts with the query, then a row whose own words hold every term, then one whose breadcrumb completes the query,
/// each in registry order. A row no term of whose own words matches is left to its section.
pub fn search(server_scope: bool, query: &str, access: &Access) -> Vec<Found> {
    let Some((normalized, terms)) = terms_of(query) else {
        return Vec::new();
    };
    let mut found = matches(available(server_scope, access), &normalized, &terms, |e| {
        format!("{} / {}", t(e.group), t(e.label))
    });
    // A stable sort keeps registry order within a rank, as the web's sort does.
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, f)| f).collect()
}

/// The settings frame's search (design §8): every audience at once, the person's own sections, with `server` (its name and
/// the person's access there) the server's sections that access allows, and with `runs_host` the host's. Every term matches
/// at a word's start; best first (an exact label, then a label prefix, then the rest), the person's own before the
/// server's and the host's within a rank; at most [`FRAME_CAP`]. The breadcrumb is [`crumb`]'s.
pub fn search_all(query: &str, server: Option<(&str, &Access)>, runs_host: bool) -> Vec<Found> {
    let Some((normalized, terms)) = terms_of(query) else {
        return Vec::new();
    };
    let mut found = matches(
        available(false, &Access::default()),
        &normalized,
        &terms,
        |e| crumb(e.section, None),
    );
    if let Some((name, access)) = server {
        found.extend(matches(available(true, access), &normalized, &terms, |e| {
            crumb(e.section, Some(name))
        }));
    }
    if runs_host {
        let host = REGISTRY
            .iter()
            .filter(|e| matches!(e.section, Section::Host(_)));
        found.extend(matches(host, &normalized, &terms, |e| {
            crumb(e.section, None)
        }));
    }
    // Stable: registry order (the person's own first) within a rank.
    found.sort_by_key(|(rank, _)| *rank);
    found.truncate(FRAME_CAP);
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

    /// Review of Task 6: the index's gate and the server host's (`server_settings::model::visible`) never drift. Every
    /// server section, under each single permission, none, all and not yet read, is searchable exactly when the host
    /// offers it.
    #[test]
    fn the_index_gates_each_server_section_as_the_host_shows_it() {
        let flags = |i: usize| -> [bool; 6] { std::array::from_fn(|j| i == j || i == 6) };
        let mut cases: Vec<(bool, [bool; 6])> = (0..8).map(|i| (true, flags(i))).collect();
        cases.push((false, flags(6)));
        for (loaded, f) in cases {
            let index = Access {
                loaded,
                manage_community: f[0],
                manage_channels: f[1],
                manage_roles: f[2],
                create_invite: f[3],
                ban_members: f[4],
                view_audit_log: f[5],
            };
            let host = dilla_client::state::server_admin::Access {
                loaded,
                manage_community: f[0],
                manage_channels: f[1],
                manage_roles: f[2],
                create_invite: f[3],
                ban_members: f[4],
                view_audit_log: f[5],
                ..Default::default()
            };
            for &section in ServerSection::ALL {
                let entry = REGISTRY
                    .iter()
                    .find(|e| e.section == Section::Server(section))
                    .unwrap_or_else(|| panic!("{section:?} is in the index"));
                assert_eq!(
                    entry.need.met(&index),
                    crate::screens::server_settings::model::visible(section, &host),
                    "{section:?} under loaded={loaded} {f:?}"
                );
            }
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

    /// e2e/web/search-settings.spec.ts: "microphone test" finds the Voice section first; since the settings redesign it is
    /// "Voice & audio" ("You / Voice & audio").
    #[test]
    fn microphone_test_finds_the_voice_section() {
        let found = search(false, "microphone test", &Access::default());
        assert_eq!(found[0].breadcrumb, "You / Voice & audio");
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

    /// Settings redesign decision 4: Appearance has no theme any more, so the theme's words do not land on it (final
    /// review M3).
    #[test]
    fn theme_words_do_not_find_appearance() {
        for q in ["theme", "dark", "light", "contrast"] {
            assert!(
                !search(false, q, &Access::default())
                    .iter()
                    .any(|f| f.section == Section::User(UserSection::Appearance)),
                "{q:?} is not Appearance's"
            );
        }
        for q in ["density", "motion"] {
            assert!(
                search(false, q, &Access::default())
                    .iter()
                    .any(|f| f.section == Section::User(UserSection::Appearance)),
                "{q:?} finds Appearance"
            );
        }
    }

    /// Settings redesign Task 12: the contacts moved to Safety numbers, so their words did; Privacy keeps what leaves
    /// this device and who is blocked.
    #[test]
    fn safety_number_finds_safety_numbers_first() {
        for q in [
            "safety number",
            "changed key",
            "compare",
            "verify contact trust key",
        ] {
            let found = search(false, q, &Access::default());
            assert_eq!(
                found[0].section,
                Section::User(UserSection::SafetyNumbers),
                "{q:?}"
            );
            assert!(
                !found
                    .iter()
                    .any(|f| f.section == Section::User(UserSection::Privacy)),
                "{q:?} is not Privacy's any more"
            );
        }
        for q in ["gif", "link preview", "blocked", "unblock"] {
            let found = search(false, q, &Access::default());
            assert!(
                found
                    .iter()
                    .any(|f| f.section == Section::User(UserSection::Privacy)),
                "{q:?} finds Privacy"
            );
        }
    }

    #[test]
    fn an_empty_query_finds_nothing_and_a_label_beats_a_keyword() {
        assert!(search(false, "   ", &Access::default()).is_empty());
        let found = search(false, "voice", &Access::default());
        assert_eq!(found[0].label, "Voice & audio");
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

    /// The settings redesign (design §8): the frame's search covers both audiences, the person's own first within a rank,
    /// with "You / {section}" or "{server} / {section}" under each; a server's sections follow the access; at most 12.
    #[test]
    fn search_all_ranks_both_audiences_and_caps_at_twelve() {
        let found = search_all("roles", Some(("Midgard", &everything())), false);
        assert_eq!(found[0].label, "Roles");
        assert_eq!(found[0].breadcrumb, "Midgard / Roles");
        let found = search_all("profile", Some(("Midgard", &everything())), false);
        assert_eq!(found[0].breadcrumb, "You / Profile");
        let member = Access {
            loaded: true,
            ..Access::default()
        };
        assert!(search_all("bans", Some(("Midgard", &member)), false).is_empty());
        assert!(search_all("e", Some(("Midgard", &everything())), false).len() <= FRAME_CAP);
        // The server's name is shown, never searched.
        assert!(search_all("midgard", Some(("Midgard", &everything())), false).is_empty());
    }

    /// Task 21 review: a row is found by its own label and keywords; its breadcrumb only completes a query. "voi" lists
    /// Voice & audio first, never Release delay for its breadcrumb alone, and reaches the server's "Leave voice when
    /// idle" with a server open.
    #[test]
    fn a_rows_own_words_find_it_and_the_section_stands_for_the_rest() {
        let found = search_all("voi", Some(("Midgard", &everything())), false);
        let labels: Vec<&str> = found.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(
            found[0].label,
            t("settingsRedesign.nav.voiceAudio"),
            "{labels:?}"
        );
        assert!(found[0].anchor.is_none());
        assert!(
            !labels.contains(&t("signalSettings.voice.release")),
            "{labels:?}"
        );
        assert!(
            !labels.contains(&t("signalSettings.voice.overlayCornerLabel")),
            "{labels:?}"
        );
        assert!(
            labels.contains(&t("serverSettings.music.idle")),
            "{labels:?}"
        );
        // One own term and one breadcrumb term: still found.
        let found = search_all("voice call", None, false);
        assert!(
            found.iter().any(|f| f.anchor == Some("voice-call-sounds")),
            "{found:?}"
        );
    }

    /// A row whose own words hold every term (rank 2) comes before one that needs its breadcrumb for some (rank 3):
    /// for "input voice", Input mode (its keywords say "voice activity") before Input device (only "input" is its own).
    #[test]
    fn own_words_rank_before_breadcrumb_help() {
        let found = search_all("input voice", None, false);
        let at = |id: &str| found.iter().position(|f| f.anchor == Some(id));
        let (mode, device) = (at("voice-mode"), at("voice-input"));
        assert!(mode.is_some() && device.is_some(), "{found:?}");
        assert!(mode < device, "{found:?}");
        assert_eq!(rank_of(&found[mode.unwrap()], "input voice"), 2);
        assert_eq!(rank_of(&found[device.unwrap()], "input voice"), 3);
    }

    /// The rank [`matches`] gave `f` for `query`, read back by matching again.
    fn rank_of(f: &Found, query: &str) -> u8 {
        let (normalized, terms) = terms_of(query).expect("a query");
        matches(
            available(false, &Access::default()),
            &normalized,
            &terms,
            |e| crumb(e.section, None),
        )
        .into_iter()
        .find(|(_, g)| g.label == f.label && g.anchor == f.anchor)
        .map(|(r, _)| r)
        .expect("found")
    }
}
