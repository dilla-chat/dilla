//! The settings redesign's section map (design §2, plan 2026-12-17 Task 4): the nav trees as data. "You" and "Host" are fixed;
//! a server's follows the person's access there, so a group whose sections are all hidden has no entry and is not drawn,
//! and the danger entry (Ownership for the owner, Leave server for everyone else) comes last, after a rule.
//!
//! Each entry names its group by string key (`settingsRedesign.nav.group.*`); the danger entry's group is
//! [`DANGER_GROUP`], drawn as a rule, not a heading. The gating is the server settings' own ([`model::visible`]).

use dilla_client::state::server_admin::Access;
use dilla_desktop_ui::IconName;

use crate::router::{HostSection, ServerSection, UserSection};
use crate::screens::server_settings::model;
use crate::slots::SectionId;
use crate::strings::t;

/// One item of a settings nav.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavEntry {
    pub section: SectionId,
    /// The string key of the group heading it sits under.
    pub group: &'static str,
    pub icon: IconName,
    /// The danger entry: after a rule, its label and icon in `danger`.
    pub danger: bool,
}

/// The danger entry's group: drawn as a rule, never as a heading.
pub const DANGER_GROUP: &str = "settingsRedesign.danger.group";

const ACCOUNT: &str = "settingsRedesign.nav.group.account";
const APP: &str = "settingsRedesign.nav.group.app";
const PRIVACY: &str = "settingsRedesign.nav.group.privacy";
const SUPPORT: &str = "settingsRedesign.nav.group.support";
const SERVER: &str = "settingsRedesign.nav.group.server";
const PEOPLE: &str = "settingsRedesign.nav.group.people";
const BOT: &str = "settingsRedesign.nav.group.bot";
const MODERATION: &str = "settingsRedesign.nav.group.moderation";
const HOST: &str = "settingsRedesign.nav.group.host";

const fn you(section: UserSection, group: &'static str, icon: IconName) -> NavEntry {
    NavEntry {
        section: SectionId::User(section),
        group,
        icon,
        danger: false,
    }
}

/// Design §2, You: every section, always.
static YOU: [NavEntry; 11] = [
    you(UserSection::Profile, ACCOUNT, IconName::User),
    you(UserSection::Signin, ACCOUNT, IconName::Lock),
    you(UserSection::Devices, ACCOUNT, IconName::Monitor),
    you(UserSection::Notifications, APP, IconName::Bell),
    you(UserSection::Voice, APP, IconName::Mic),
    you(UserSection::Keyboard, APP, IconName::Keyboard),
    you(UserSection::Appearance, APP, IconName::Eye),
    you(UserSection::Privacy, PRIVACY, IconName::EyeOff),
    you(UserSection::SafetyNumbers, PRIVACY, IconName::ShieldCheck),
    you(UserSection::About, SUPPORT, IconName::Info),
    you(UserSection::Diagnostics, SUPPORT, IconName::Activity),
];

/// The You nav, in design §2's order and groups.
pub fn you_entries() -> &'static [NavEntry] {
    &YOU
}

/// The Host side (moderation boards, q02).
static HOST_SIDE: [NavEntry; 1] = [NavEntry {
    section: SectionId::Host(HostSection::Reports),
    group: HOST,
    icon: IconName::Inbox,
    danger: false,
}];

/// The Host nav. The settings host shows it only to the people who run the host.
pub fn host_entries() -> &'static [NavEntry] {
    &HOST_SIDE
}

/// A server section's group and icon (design §2); the danger entry's icon is the owner's or the leaver's.
fn server_place(section: ServerSection, is_owner: bool) -> (&'static str, IconName) {
    use ServerSection::*;
    match section {
        Overview => (SERVER, IconName::Server),
        Channels => (SERVER, IconName::Hash),
        Emoji => (SERVER, IconName::Smile),
        Members => (PEOPLE, IconName::Users),
        Roles => (PEOPLE, IconName::Shield),
        SelfRoles => (PEOPLE, IconName::UserCheck),
        Invites => (PEOPLE, IconName::Link),
        Bot => (BOT, IconName::Bot),
        Music => (BOT, IconName::Music),
        NewMembers => (BOT, IconName::UserPlus),
        Bans => (MODERATION, IconName::Ban),
        ModerationLog => (MODERATION, IconName::List),
        Danger if is_owner => (DANGER_GROUP, IconName::Crown),
        Danger => (DANGER_GROUP, IconName::LogOut),
    }
}

/// A server's nav for someone with `access` there: the sections it allows (the server settings' own gating), in design
/// §2's order, so a group with none of its sections has no entry; the danger entry last. Nothing before the access is
/// read.
pub fn server_entries(access: &Access, is_owner: bool) -> Vec<NavEntry> {
    let mut out: Vec<NavEntry> = ServerSection::ALL
        .iter()
        .copied()
        .filter(|s| model::visible(*s, access))
        .map(|s| {
            let (group, icon) = server_place(s, is_owner);
            NavEntry {
                section: SectionId::Server(s),
                group,
                icon,
                danger: s == ServerSection::Danger,
            }
        })
        .collect();
    // The danger entry comes last whatever the enum's order.
    out.sort_by_key(|e| e.danger);
    out
}

/// The group headings `entries` draw, in order: one per run of a group; the danger entry's rule is not one.
pub fn headings(entries: &[NavEntry]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for e in entries.iter().filter(|e| !e.danger) {
        if out.last() != Some(&e.group) {
            out.push(e.group);
        }
    }
    out
}

/// A section's nav label (design §2). The danger entry reads "Ownership" for the owner and "Leave server" for anyone
/// else.
pub fn label(section: SectionId, is_owner: bool) -> &'static str {
    match section {
        SectionId::User(s) => t(match s {
            UserSection::Profile => "workspace.profile",
            UserSection::Signin => "workspace.signin",
            UserSection::Devices => "settingsRedesign.nav.devicesSync",
            UserSection::Notifications => "workspace.notifications",
            UserSection::Voice => "settingsRedesign.nav.voiceAudio",
            UserSection::Keyboard => "workspace.keyboard",
            UserSection::Appearance => "workspace.appearance",
            UserSection::Privacy => "workspace.privacy",
            UserSection::SafetyNumbers => "settingsRedesign.nav.safetyNumbers",
            UserSection::About => "settingsRedesign.nav.about",
            UserSection::Diagnostics => "workspace.diagnostics",
        }),
        SectionId::Server(s) => t(match s {
            ServerSection::Overview => "workspace.overview",
            ServerSection::Channels => "workspace.channels",
            ServerSection::Emoji => "settingsRedesign.nav.emojiGifs",
            ServerSection::Members => "workspace.members",
            ServerSection::Roles => "workspace.roles",
            ServerSection::SelfRoles => "workspace.selfRoles",
            ServerSection::Invites => "workspace.invites",
            ServerSection::Bot => "workspace.bot",
            ServerSection::Music => "workspace.music",
            ServerSection::NewMembers => "settingsRedesign.nav.newMembers",
            ServerSection::Bans => "workspace.bans",
            ServerSection::ModerationLog => "workspace.moderationLog",
            ServerSection::Danger if is_owner => "settingsRedesign.nav.ownership",
            ServerSection::Danger => "settingsRedesign.nav.leave",
        }),
        SectionId::Host(HostSection::Reports) => t("settingsRedesign.nav.reports"),
    }
}

/// Whether a section takes the wide content column (design §2: 920 px): Channels, Members, Roles, Bans, Moderation
/// log, and the host's Reports.
pub fn wide(section: SectionId) -> bool {
    matches!(
        section,
        SectionId::Server(
            ServerSection::Channels
                | ServerSection::Members
                | ServerSection::Roles
                | ServerSection::Bans
                | ServerSection::ModerationLog
        ) | SectionId::Host(HostSection::Reports)
    )
}
